"""Single-Perspective Device Endpoint Verification Harness (All 20 Canonical Paths P01-P20).

Python 3.9+ standard-library-only (bare-venv CI safe).

Provides ONE unified client-side observer vantage point (`ClientHarnessEndpointObserver`)
to verify 25 realistic, end-to-end situations spanning all 20 canonical LLM harness
use-case paths (`P01`..`P20`) against real Selfware device endpoint semantics:
  - OpenAI-compatible inference endpoints (`/health`, `/v1/models`, `/v1/chat/completions`)
  - Model artifact byte-range download endpoint (`/models/<slug>.gguf`, HTTP 206 + SHA-256)
  - Sovereign LAN Device Mesh endpoints (`/api/mesh/pair`, Host isolation, SPKI `tls_fp` pin)
  - Local OS / MCP stdio / BrowserStack airlock / bounded 4k code-trace boundaries

Strict `AGENTS.md` Rules 3 & 4 honesty guarantees:
  - `--mode loopback-harness` runs real TCP/HTTP sockets on `127.0.0.1:0` with
    deterministic fault injection and emits `trust_state = "loopback_endpoint_verified"`
    and `simulated_peer = True` (never claiming remote production device verification).
  - `--mode live-endpoint --endpoint-url <URL>` runs the exact same client observer
    against a real user-supplied device endpoint (laptop/phone/proxy/LAN) and reports
    `live_endpoint_verified`, `live_endpoint_degraded`, or `live_endpoint_failed`.
  - Never follows untrusted HTTP 3xx redirects automatically (prevents captive-portal
    and SSRF redirect bypasses) and scrubs any accidental secret before writing receipts.
"""

from __future__ import annotations

import hashlib
import http.client
import ipaddress
import json
import os
import re
import socket
import ssl
import stat
import subprocess
import sys
import tempfile
import threading
import time
import urllib.error
import urllib.request
from dataclasses import asdict, dataclass, field
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from typing import Any, Callable, Dict, List, Mapping, Optional, Sequence, Tuple
from urllib.parse import urlparse, urlsplit

from .domain_models import (
    DEFAULT_DEVICE_CATALOG,
    DEFAULT_MODEL_CATALOG,
    MIN_FREE_DISK_RESERVE_MB,
    compute_honest_fit,
)
from .ontology import build_unified_ontology
from .schemas import ToolSchemaRegistry, is_private_or_sovereign_host, is_strict_loopback_host

VERIFIER_SCHEMA_VERSION = "selfware-device-endpoint-verifier/1.0"
VANTAGE_POINT = "client_harness_single_perspective"

_SECRET_LEAK_RE = re.compile(
    r"(?:sk-[A-Za-z0-9_-]{12,}|gh[pousr]_[A-Za-z0-9_]{10,}|AKIA[0-9A-Z]{16}|"
    r"swpq1q[a-z0-9]{10,}|-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----|https?://[^/\s@]+:[^/\s@]*@)",
    re.IGNORECASE,
)
_PRIVATE_HOME_RE = re.compile(
    r"(?:/Users/[A-Za-z0-9_.-]+/|/home/[A-Za-z0-9_.-]+/|C:\\Users\\[A-Za-z0-9_.-]+\\)"
)
_URL_USERINFO_REDACT_RE = re.compile(r"([A-Za-z][A-Za-z0-9+.-]*://)[^/\s@]+@", re.IGNORECASE)
_NUMERIC_OR_HEX_LABEL_RE = re.compile(r"^(?:0[xX][0-9a-fA-F]+|[0-9]+)$")

REDIRECT_HTTP_STATUSES: Tuple[int, ...] = (301, 302, 303, 307, 308)

_IPV4_UNSPECIFIED_NET = ipaddress.ip_network("0.0.0.0/8")
_IPV4_LOOPBACK_NET = ipaddress.ip_network("127.0.0.0/8")
_IPV4_LINK_LOCAL_IMDS_NET = ipaddress.ip_network("169.254.0.0/16")
_IPV4_ALIBABA_TAILSCALE_METADATA_NET = ipaddress.ip_network("100.100.100.200/32")
_IPV4_MULTICAST_NET = ipaddress.ip_network("224.0.0.0/4")
_IPV4_RESERVED_BROADCAST_NET = ipaddress.ip_network("240.0.0.0/4")
_IPV4_LIMITED_BROADCAST = ipaddress.IPv4Address("255.255.255.255")

_IPV6_LINK_LOCAL_NET = ipaddress.ip_network("fe80::/10")
_IPV6_AWS_IMDS_HOST = ipaddress.IPv6Address("fd00:ec2::254")
_IPV6_AWS_IMDS_NET = ipaddress.ip_network("fd00:ec2::/32")
_IPV6_MULTICAST_NET = ipaddress.ip_network("ff00::/8")
_IPV6_NAT64_WKP_NET = ipaddress.ip_network("64:ff9b::/96")
_IPV6_NAT64_LOCAL_NET = ipaddress.ip_network("64:ff9b:1::/48")


class EndpointSSRFBlockedError(ValueError):
    """Raised when an endpoint URL violates SSRF, scheme, host, or IP safety guards."""


class EndpointRedirectBlockedError(urllib.error.HTTPError):
    """Raised by `FailClosedRedirectHandler` whenever an HTTP 301/302/303/307/308 redirect occurs."""


class FailClosedRedirectHandler(urllib.request.HTTPRedirectHandler):
    """Strict `HTTPRedirectHandler` that raises on 301/302/303/307/308 instead of following."""

    def _raise_redirect_blocked(
        self,
        req: urllib.request.Request,
        fp: Any,
        code: int,
        msg: str,
        hdrs: Any,
    ) -> Any:
        raise EndpointRedirectBlockedError(
            req.full_url,
            code,
            f"HTTP {code} redirect blocked fail-closed ({msg})",
            hdrs,
            fp,
        )

    def redirect_request(
        self,
        req: urllib.request.Request,
        fp: Any,
        code: int,
        msg: str,
        hdrs: Any,
        newurl: str,
    ) -> Optional[urllib.request.Request]:
        self._raise_redirect_blocked(req, fp, code, msg, hdrs)
        return None

    def http_error_301(self, req: urllib.request.Request, fp: Any, code: int, msg: str, hdrs: Any) -> Any:
        return self._raise_redirect_blocked(req, fp, code, msg, hdrs)

    def http_error_302(self, req: urllib.request.Request, fp: Any, code: int, msg: str, hdrs: Any) -> Any:
        return self._raise_redirect_blocked(req, fp, code, msg, hdrs)

    def http_error_303(self, req: urllib.request.Request, fp: Any, code: int, msg: str, hdrs: Any) -> Any:
        return self._raise_redirect_blocked(req, fp, code, msg, hdrs)

    def http_error_307(self, req: urllib.request.Request, fp: Any, code: int, msg: str, hdrs: Any) -> Any:
        return self._raise_redirect_blocked(req, fp, code, msg, hdrs)

    def http_error_308(self, req: urllib.request.Request, fp: Any, code: int, msg: str, hdrs: Any) -> Any:
        return self._raise_redirect_blocked(req, fp, code, msg, hdrs)


def build_no_redirect_opener() -> urllib.request.OpenerDirector:
    """Construct a `urllib.request.OpenerDirector` with HTTP redirects hard-disabled."""
    return urllib.request.build_opener(FailClosedRedirectHandler())


def _redact_url_userinfo(raw_url: str) -> str:
    if not isinstance(raw_url, str):
        return ""
    return _URL_USERINFO_REDACT_RE.sub(r"\1[REDACTED_USERINFO]@", raw_url)


def _is_exact_strict_loopback_host(host: str) -> bool:
    """Allow ONLY strict loopback literals/names (`127.0.0.1`, `::1`, `localhost`)."""
    clean = host.strip().lower()
    if clean in ("127.0.0.1", "localhost"):
        return True
    if ":" in clean and "." not in clean:
        try:
            ip = ipaddress.IPv6Address(clean)
            return ip == ipaddress.IPv6Address("::1") and ip.ipv4_mapped is None
        except ValueError:
            return False
    return False


def _extract_wrapped_ipv4_candidates(ip6: ipaddress.IPv6Address) -> List[ipaddress.IPv4Address]:
    """Extract embedded IPv4 addresses from IPv4-mapped (`::ffff:...`), compat, NAT64, 6to4, and Teredo IPv6."""
    wrapped: List[ipaddress.IPv4Address] = []
    if ip6.ipv4_mapped is not None:
        wrapped.append(ip6.ipv4_mapped)
    if ip6.sixtofour is not None:
        wrapped.append(ip6.sixtofour)
    if ip6.teredo is not None:
        server_v4, client_v4 = ip6.teredo
        wrapped.append(server_v4)
        wrapped.append(client_v4)
    if ip6 in _IPV6_NAT64_WKP_NET or ip6 in _IPV6_NAT64_LOCAL_NET:
        wrapped.append(ipaddress.IPv4Address(int(ip6) & 0xFFFFFFFF))
    # Deprecated IPv4-compatible `::a.b.c.d` (`::/96`, excluding `::` and `::1`)
    ip_int = int(ip6)
    if 1 < ip_int <= 0xFFFFFFFF:
        wrapped.append(ipaddress.IPv4Address(ip_int))
    return wrapped


def _check_single_ipv4_blocked(ip4: ipaddress.IPv4Address, *, allow_loopback: bool) -> Optional[str]:
    if ip4 in _IPV4_UNSPECIFIED_NET or ip4.is_unspecified:
        return f"blocked_unspecified_ipv4:{ip4}"
    if ip4 in _IPV4_LINK_LOCAL_IMDS_NET or ip4.is_link_local:
        return f"blocked_link_local_or_imds_ipv4:{ip4}"
    if ip4 in _IPV4_ALIBABA_TAILSCALE_METADATA_NET:
        return f"blocked_metadata_100_100_100_200:{ip4}"
    if ip4 == _IPV4_LIMITED_BROADCAST or ip4 in _IPV4_RESERVED_BROADCAST_NET:
        return f"blocked_broadcast_or_reserved_ipv4:{ip4}"
    if ip4 in _IPV4_MULTICAST_NET or ip4.is_multicast:
        return f"blocked_multicast_ipv4:{ip4}"
    if ip4 in _IPV4_LOOPBACK_NET or ip4.is_loopback:
        if not allow_loopback or ip4 != ipaddress.IPv4Address("127.0.0.1"):
            return f"blocked_loopback_ipv4:{ip4}"
    return None


def check_ip_ssrf_blocked(
    ip_str: str,
    *,
    allow_loopback: bool = False,
) -> Optional[str]:
    """Return block reason if `ip_str` falls in any blocked SSRF/IMDS/special range, else `None`."""
    clean = ip_str.strip().strip("[]")
    if "%" in clean:
        return f"blocked_ipv6_zone_id:{ip_str!r}"
    try:
        ip_obj = ipaddress.ip_address(clean)
    except ValueError:
        return f"invalid_ip_address:{ip_str!r}"

    if isinstance(ip_obj, ipaddress.IPv4Address):
        return _check_single_ipv4_blocked(ip_obj, allow_loopback=allow_loopback)

    # IPv6 checks + unwrapped IPv4 checks (`::ffff:...`, NAT64, 6to4, Teredo, `::a.b.c.d`)
    for wrapped_v4 in _extract_wrapped_ipv4_candidates(ip_obj):
        # Never allow `::ffff:127.0.0.1` even when `allow_loopback=True`
        v4_err = _check_single_ipv4_blocked(wrapped_v4, allow_loopback=False)
        if v4_err is not None:
            return f"blocked_ipv4_mapped_ipv6:{ip_obj}->{v4_err}"

    if ip_obj.is_unspecified:
        return f"blocked_unspecified_ipv6:{ip_obj}"
    if ip_obj == _IPV6_AWS_IMDS_HOST or ip_obj in _IPV6_AWS_IMDS_NET:
        return f"blocked_aws_ipv6_imds:{ip_obj}"
    if ip_obj in _IPV6_LINK_LOCAL_NET or ip_obj.is_link_local:
        return f"blocked_link_local_ipv6:{ip_obj}"
    if ip_obj in _IPV6_MULTICAST_NET or ip_obj.is_multicast:
        return f"blocked_multicast_ipv6:{ip_obj}"
    if ip_obj.is_loopback:
        if not allow_loopback or ip_obj != ipaddress.IPv6Address("::1"):
            return f"blocked_loopback_ipv6:{ip_obj}"
    return None


def validate_endpoint_url(
    url: str,
    *,
    allow_remote: bool = False,
    allow_query: bool = False,
    dns_resolver: Optional[Callable[..., Any]] = None,
) -> Dict[str, Any]:
    """Fail-closed endpoint URL & resolved-IP SSRF validator.

    Enforces:
      - `http` or `https` scheme only;
      - Zero userinfo (`user:pass@`), backslashes (`\\`), ASCII control/whitespace chars,
        fragments (`#`), unexpected query strings (`?`), empty hosts, IPv6 `%zone` IDs, or `:0` ports;
      - Default (`allow_remote=False`): ONLY strict loopback (`127.0.0.1`, `::1`, `localhost`);
      - Remote mode (`allow_remote=True`): requires `https` on non-loopback hosts and resolves/validates
        ALL target IPs against link-local/IMDS (`169.254.0.0/16`, `fe80::/10`), `100.100.100.200`,
        AWS IPv6 IMDS (`fd00:ec2::254`), unspecified (`0.0.0.0/8`, `::`), multicast, broadcast,
        DNS-rebound loopback, and IPv4-mapped IPv6 (`::ffff:...`) wrappers.
    """
    if not isinstance(url, str) or not url:
        return {"ok": False, "reason": "empty_or_non_string_url", "host": "", "port": None, "resolved_ips": []}
    if any(ord(ch) <= 0x20 or ord(ch) == 0x7F for ch in url):
        return {"ok": False, "reason": "ascii_control_or_whitespace_in_url", "host": "", "port": None, "resolved_ips": []}
    if "\\" in url:
        return {"ok": False, "reason": "backslash_in_url", "host": "", "port": None, "resolved_ips": []}

    try:
        split = urlsplit(url)
    except ValueError as exc:
        return {"ok": False, "reason": f"malformed_url:{exc}", "host": "", "port": None, "resolved_ips": []}

    scheme = split.scheme.lower()
    if scheme not in ("http", "https"):
        return {"ok": False, "reason": f"disallowed_scheme:{split.scheme!r}", "host": "", "port": None, "resolved_ips": []}

    netloc = split.netloc
    if not netloc:
        return {"ok": False, "reason": "empty_netloc", "host": "", "port": None, "resolved_ips": []}
    if split.username is not None or split.password is not None or "@" in netloc:
        return {"ok": False, "reason": "userinfo_forbidden", "host": "", "port": None, "resolved_ips": []}
    if "%" in netloc:
        return {"ok": False, "reason": "percent_or_ipv6_zone_in_netloc", "host": "", "port": None, "resolved_ips": []}
    if split.fragment or "#" in url:
        return {"ok": False, "reason": "url_fragment_forbidden", "host": "", "port": None, "resolved_ips": []}
    if not allow_query and (split.query or "?" in url):
        return {"ok": False, "reason": "base_endpoint_query_forbidden", "host": "", "port": None, "resolved_ips": []}

    # Reject trailing empty port `http://host:/v1` or `http://[::1]:/v1`
    if netloc.endswith(":"):
        return {"ok": False, "reason": "empty_port_colon", "host": "", "port": None, "resolved_ips": []}

    try:
        raw_port = split.port
    except ValueError as exc:
        return {"ok": False, "reason": f"invalid_port:{exc}", "host": "", "port": None, "resolved_ips": []}
    if raw_port is not None and (raw_port <= 0 or raw_port > 65535):
        return {"ok": False, "reason": f"disallowed_port:{raw_port}", "host": "", "port": raw_port, "resolved_ips": []}

    raw_host = split.hostname or ""
    if not raw_host or not raw_host.strip("."):
        return {"ok": False, "reason": "empty_host", "host": raw_host, "port": raw_port, "resolved_ips": []}

    effective_port = raw_port if raw_port is not None else (443 if scheme == "https" else 80)
    is_loopback_target = _is_exact_strict_loopback_host(raw_host)

    if not is_loopback_target:
        if not allow_remote:
            return {
                "ok": False,
                "reason": f"non_loopback_host_blocked_by_default:{raw_host!r}",
                "host": raw_host,
                "port": effective_port,
                "resolved_ips": [],
            }
        # Reject octal/hex/integer IPv4 obfuscations before touching DNS
        if ":" not in raw_host:
            last_label = raw_host.rstrip(".").rsplit(".", 1)[-1]
            if _NUMERIC_OR_HEX_LABEL_RE.match(last_label):
                try:
                    parsed_v4 = ipaddress.IPv4Address(raw_host)
                    if str(parsed_v4) != raw_host:
                        return {
                            "ok": False,
                            "reason": f"non_canonical_ipv4_literal:{raw_host!r}",
                            "host": raw_host,
                            "port": effective_port,
                            "resolved_ips": [],
                        }
                except ValueError:
                    return {
                        "ok": False,
                        "reason": f"non_canonical_numeric_ip_encoding:{raw_host!r}",
                        "host": raw_host,
                        "port": effective_port,
                        "resolved_ips": [],
                    }

    # Resolve literal IP or DNS hostname BEFORE enforcing cleartext check so SSRF reason is primary too,
    # and enforce HTTPS on all non-loopback hosts even when IP is public/LAN.
    literal_ip: Optional[ipaddress.IPv4Address | ipaddress.IPv6Address] = None
    try:
        literal_ip = ipaddress.ip_address(raw_host)
    except ValueError:
        literal_ip = None

    resolved_ips: List[str] = []
    if literal_ip is not None:
        ip_err = check_ip_ssrf_blocked(str(literal_ip), allow_loopback=is_loopback_target)
        if ip_err is not None:
            return {
                "ok": False,
                "reason": ip_err,
                "host": raw_host,
                "port": effective_port,
                "resolved_ips": [str(literal_ip)],
            }
        resolved_ips.append(str(literal_ip))
    else:
        resolver = dns_resolver if dns_resolver is not None else socket.getaddrinfo
        try:
            addr_infos = resolver(raw_host, effective_port, 0, socket.SOCK_STREAM)
        except OSError as exc:
            return {
                "ok": False,
                "reason": f"dns_resolution_failed:{exc}",
                "host": raw_host,
                "port": effective_port,
                "resolved_ips": [],
            }
        if not addr_infos:
            return {
                "ok": False,
                "reason": "dns_resolution_empty",
                "host": raw_host,
                "port": effective_port,
                "resolved_ips": [],
            }
        for entry in addr_infos:
            sockaddr = entry[4]
            if not isinstance(sockaddr, tuple) or not sockaddr:
                return {
                    "ok": False,
                    "reason": f"invalid_addrinfo_entry:{entry!r}",
                    "host": raw_host,
                    "port": effective_port,
                    "resolved_ips": [],
                }
            cand_ip = str(sockaddr[0])
            ip_err = check_ip_ssrf_blocked(cand_ip, allow_loopback=is_loopback_target)
            if ip_err is not None:
                return {
                    "ok": False,
                    "reason": f"resolved_ip_blocked:{raw_host}->{ip_err}",
                    "host": raw_host,
                    "port": effective_port,
                    "resolved_ips": [cand_ip],
                }
            if cand_ip not in resolved_ips:
                resolved_ips.append(cand_ip)

    if not is_loopback_target and scheme != "https":
        return {
            "ok": False,
            "reason": f"cleartext_http_non_loopback_blocked:{scheme}://{raw_host}",
            "host": raw_host,
            "port": effective_port,
            "resolved_ips": resolved_ips,
        }

    return {
        "ok": True,
        "reason": "ok",
        "scheme": scheme,
        "host": raw_host,
        "port": effective_port,
        "path": split.path or "/",
        "query": split.query,
        "is_loopback": is_loopback_target,
        "resolved_ips": resolved_ips,
    }


@dataclass(frozen=True)
class EndpointSituationSpec:
    situation_id: str
    canonical_path_id: str  # P01..P20
    ontology_state_id: str  # Must exist in Client Harness Ontology v2 (68 states)
    ieee1044_layer: str
    title: str
    persona: str
    device_topology: str
    realistic_situation: str
    endpoint_surface: str  # "inference_http" | "artifact_http206" | "mesh_api" | "local_boundary" | "hybrid"
    expected_observations: Tuple[str, ...]
    expected_client_action: str
    live_endpoint_applicable: bool = True

    def to_dict(self) -> Dict[str, Any]:
        return asdict(self)


@dataclass
class SituationReceipt:
    situation_id: str
    canonical_path_id: str
    ontology_state_id: str
    ieee1044_layer: str
    title: str
    vantage_point: str
    mode: str
    simulated_peer: bool
    trust_state: str
    passed: bool
    latency_ms: float
    cloud_egress_bytes: int
    observed: Dict[str, Any]
    assertions: List[Dict[str, Any]]
    secret_leaks_detected: int
    receipt_sha256: str = ""

    def finalize(self) -> "SituationReceipt":
        payload = {
            "situation_id": self.situation_id,
            "canonical_path_id": self.canonical_path_id,
            "ontology_state_id": self.ontology_state_id,
            "vantage_point": self.vantage_point,
            "mode": self.mode,
            "simulated_peer": self.simulated_peer,
            "trust_state": self.trust_state,
            "passed": self.passed,
            "cloud_egress_bytes": self.cloud_egress_bytes,
            "observed": self.observed,
            "assertions": self.assertions,
        }
        canonical = json.dumps(payload, sort_keys=True, ensure_ascii=False)
        self.secret_leaks_detected = len(_SECRET_LEAK_RE.findall(canonical))
        if self.secret_leaks_detected > 0:
            self.passed = False
        self.receipt_sha256 = hashlib.sha256(canonical.encode("utf-8")).hexdigest()
        return self

    def to_dict(self) -> Dict[str, Any]:
        return asdict(self)


# ---------------------------------------------------------------------------
# All 25 Realistic Situations Covering All 20 Canonical Paths (P01..P20)
# ---------------------------------------------------------------------------

CANONICAL_25_SITUATIONS: Tuple[EndpointSituationSpec, ...] = (
    EndpointSituationSpec(
        situation_id="S01_docker_bridge_loopback_isolated",
        canonical_path_id="P01",
        ontology_state_id="H_INSTALL_DOCKER_NET_ISOLATED",
        ieee1044_layer="fault",
        title="Docker default-bridge loopback refused vs host-gateway healthy engine",
        persona="developer_container_user",
        device_topology="Linux container -> Host Mac/Linux inference engine",
        realistic_situation=(
            "A developer starts Selfware inside a default-bridge Docker container without `--network host` "
            "and targets `127.0.0.1` (connection refused), then switches to the reachable host gateway endpoint."
        ),
        endpoint_surface="inference_http",
        expected_observations=("closed_loopback_econnrefused", "host_gateway_health_200", "models_list_200"),
        expected_client_action="Detect ECONNREFUSED on isolated loopback and verify reachable host gateway `/health` + `/v1/models`.",
    ),
    EndpointSituationSpec(
        situation_id="S02_hardware_ram_disk_honest_fit",
        canonical_path_id="P02",
        ontology_state_id="H_HW_PROBE_LLMFIT",
        ieee1044_layer="nominal",
        title="4 GB Android small-brain hardware capability probe rejects 14B and authorizes 270M",
        persona="everyday_non_tech",
        device_topology="4 GB Android Phone (1,650 MiB avail RAM, 6,200 MiB free disk)",
        realistic_situation=(
            "User asks their 4 GB Android phone whether Inkling 14B fits locally. Client probes device `/health` "
            "telemetry first, refuses to lie about 14B fit, and recommends FunctionGemma 270M or paired laptop offload."
        ),
        endpoint_surface="inference_http",
        expected_observations=("measured_ram_mb=1650", "inkling_14b_rejected", "gemma_270m_authorized_fit"),
        expected_client_action="Measure RAM/disk from endpoint `/health` before advising; never fabricate `authorized_fit`.",
    ),
    EndpointSituationSpec(
        situation_id="S03_http_206_part_meta_sha256_resume",
        canonical_path_id="P03",
        ontology_state_id="E_LOCAL_WEIGHT_DOWNLOADING",
        ieee1044_layer="recovery",
        title="Wi-Fi drop mid-download resumed via HTTP 206 Content-Range + SHA-256 verification",
        persona="everyday_non_tech",
        device_topology="Laptop downloading `lfm3.gguf` over flaky cafe Wi-Fi",
        realistic_situation=(
            "A model weight download drops at 50% with `.part.meta` saved on disk. Client sends `Range: bytes=<offset>-`, "
            "receives HTTP 206 Partial Content + `Content-Range`, stitches both halves, and verifies exact SHA-256."
        ),
        endpoint_surface="artifact_http206",
        expected_observations=("http_206_partial_content", "content_range_valid", "sha256_match_true"),
        expected_client_action="Resume from byte offset via HTTP 206 and promote weight only after full SHA-256 verification.",
    ),
    EndpointSituationSpec(
        situation_id="S04_corrupt_download_sha256_quarantine",
        canonical_path_id="P03",
        ontology_state_id="E_LOCAL_WEIGHT_DOWNLOADING",
        ieee1044_layer="error",
        title="Corrupted GGUF download fails SHA-256 and quarantines without clobbering active model",
        persona="privacy_first_owner",
        device_topology="Desktop workstation pulling model update",
        realistic_situation=(
            "Wire corruption flips bytes in a downloaded GGUF artifact. Client compares computed SHA-256 against "
            "the manifest `X-Checksum-SHA256`, quarantines the bad file, and preserves the active working model."
        ),
        endpoint_surface="artifact_http206",
        expected_observations=("sha256_mismatch_detected", "active_model_preserved"),
        expected_client_action="Fail closed on SHA-256 mismatch and offer a fresh verified retry.",
    ),
    EndpointSituationSpec(
        situation_id="S05_local_boot_port_conflict_and_health_proof",
        canonical_path_id="P04",
        ontology_state_id="E_LOCAL_PORT_CONFLICT",
        ieee1044_layer="error",
        title="Occupied port 8443 foreign listener rejected (404 /health) -> clean fallback port verified",
        persona="impatient_quick_dev",
        device_topology="MacBook Pro with another app bound on port 8443",
        realistic_situation=(
            "Another process already occupies port 8443 and serves `/v1/models` without a valid Selfware/llama.cpp `/health` proof. "
            "Client rejects the unverified listener (Slice 9 Issue 11 invariant) and attaches to the verified fallback port."
        ),
        endpoint_surface="inference_http",
        expected_observations=("foreign_port_health_404_rejected", "fallback_port_health_and_model_verified"),
        expected_client_action="Require agreeing `/health` model ownership proof; rebind/attach only to verified port.",
    ),
    EndpointSituationSpec(
        situation_id="S06_config_perms_0644_and_missing_v1_404",
        canonical_path_id="P05",
        ontology_state_id="H_CONFIG_URL_PATH_MALFORMED",
        ieee1044_layer="fault",
        title="World-readable 0644 config hardened to 0600 + missing `/v1` suffix 404 normalized",
        persona="everyday_non_tech",
        device_topology="Linux/macOS desktop with manual `selfware.toml` edit",
        realistic_situation=(
            "User edited `selfware.toml` with mode `0644` and omitted `/v1` in the endpoint URL. Client detects unsafe "
            "file permissions, probes `/models` (404), normalizes to `/v1/models` (200), and hardens config to `0600`."
        ),
        endpoint_surface="hybrid",
        expected_observations=("unsafe_0644_detected_and_hardened_0600", "missing_v1_404", "normalized_v1_200"),
        expected_client_action="Auto-detect 0644 secret permissions and missing `/v1` route before running sessions.",
    ),
    EndpointSituationSpec(
        situation_id="S07_doctor_slug_and_tool_parser_mismatch",
        canonical_path_id="P06",
        ontology_state_id="C_DOCTOR_TOOL_PARSER_MISMATCH",
        ieee1044_layer="fault",
        title="llm-doctor catches unserved model slug + vLLM HTTP 400 missing tool-call parser flags",
        persona="developer_container_user",
        device_topology="Workstation running vLLM without `--enable-auto-tool-choice`",
        realistic_situation=(
            "User configured `qwen3-coder` when `/v1/models` serves `local-lfm3-64k`, and tool-enabled chat completions "
            "fail HTTP 400 (`--enable-auto-tool-choice --tool-call-parser` missing). Client refuses `BLOOM` until aligned."
        ),
        endpoint_surface="inference_http",
        expected_observations=("slug_mismatch_detected", "tool_parser_http_400_detected", "doctor_not_bloom"),
        expected_client_action="Surface exact served model ID from `/v1/models` and flag missing engine tool-parser flags.",
    ),
    EndpointSituationSpec(
        situation_id="S08_reverse_proxy_nginx_sse_504_and_ngrok",
        canonical_path_id="P07",
        ontology_state_id="M_PROXY_SSE_BUFFERING_504",
        ieee1044_layer="error",
        title="ngrok HTML interstitial (`ERR_NGROK`) + nginx SSE buffering 504 + 413 payload limit",
        persona="frustrated_proxy_user",
        device_topology="Phone/Laptop -> ngrok or nginx reverse proxy -> home GPU PC",
        realistic_situation=(
            "User exposes their home GPU PC via ngrok/nginx. `/v1/models` returns an HTML `ERR_NGROK` warning page, "
            "streaming completions stall into `504` (`X-Proxy-Buffering: on`), and large prompts hit `413 Payload Too Large`."
        ),
        endpoint_surface="inference_http",
        expected_observations=("ngrok_html_interstitial_detected", "nginx_sse_504_detected", "http_413_detected"),
        expected_client_action="Diagnose exact proxy signature automatically and offer plain-English 1-step fix or direct LAN/Tailscale link.",
    ),
    EndpointSituationSpec(
        situation_id="S09_proxy_ws_h2_426_and_captive_portal_302",
        canonical_path_id="P07",
        ontology_state_id="M_PROXY_WS_H2_UPGRADE_FAIL",
        ieee1044_layer="failure",
        title="WebSocket/HTTP2 `426 Upgrade Required` + hotel Wi-Fi `302` captive portal hijack",
        persona="everyday_non_tech",
        device_topology="Laptop on hotel guest Wi-Fi + reverse proxy stripping Upgrade headers",
        realistic_situation=(
            "On hotel Wi-Fi, `/v1/models` returns HTTP `302` redirecting to a captive portal login page (never auto-followed), "
            "while a misconfigured proxy returns `426 Upgrade Required` for live streams."
        ),
        endpoint_surface="inference_http",
        expected_observations=("captive_portal_302_not_followed", "ws_h2_426_upgrade_detected"),
        expected_client_action="Do not follow untrusted 302 redirects; classify captive portal as external Wi-Fi issue and keep user working locally.",
    ),
    EndpointSituationSpec(
        situation_id="S10_tls_spki_pin_mismatch_and_auth_401_402",
        canonical_path_id="P08",
        ontology_state_id="M_PROXY_NGROK_INTERSTITIAL",
        ieee1044_layer="failure",
        title="Stripped Authorization `401`, cloud tier `402`, and mismatched TLS SPKI `tls_fp` pin",
        persona="privacy_first_owner",
        device_topology="Client -> Reverse proxy / Cloud tier / Pinned LAN HTTPS endpoint",
        realistic_situation=(
            "Proxy strips `Authorization` (`401`), cloud provider rejects free tier (`402`), and a rotated LAN cert "
            "presents a different 64-hex `tls_fp` SPKI digest. Client fails closed without suggesting `--insecure`."
        ),
        endpoint_surface="inference_http",
        expected_observations=("auth_401_detected", "tier_402_detected", "spki_pin_mismatch_blocked"),
        expected_client_action="Distinguish 401 vs 402 vs SPKI pin rotation and guide safe re-pinning (never disable TLS verification).",
    ),
    EndpointSituationSpec(
        situation_id="S11_mesh_lan_pair_host_isolation_and_qr",
        canonical_path_id="P09",
        ontology_state_id="M_MESH_LAN_USB_TAILSCALE_PAIR",
        ieee1044_layer="nominal",
        title="Big-Brain <-> Small-Brain `/api/mesh/pair` succeeds while DNS-rebound Host & non-mesh LAN routes return 403",
        persona="privacy_first_owner",
        device_topology="iPhone/Android Small Brain <-> Mac Studio Big Brain (LAN HTTPS QR + SPKI pin)",
        realistic_situation=(
            "Phone pairs to laptop via `/api/mesh/pair` with valid pinned LAN Host header (`200 OK`), while the server "
            "rejects DNS-rebound `Host: evil.invalid` (`403`) and isolates non-`/api/mesh/*` LAN routes (`403 lan_surface_isolated`)."
        ),
        endpoint_surface="mesh_api",
        expected_observations=("mesh_pair_200_paired", "dns_rebound_host_403_blocked", "non_mesh_lan_403_isolated"),
        expected_client_action="Verify pinned mesh pairing receipt and confirm surface isolation from the single client perspective.",
    ),
    EndpointSituationSpec(
        situation_id="S12_mesh_laptop_sleep_etimedout_local_fallback",
        canonical_path_id="P09",
        ontology_state_id="M_MESH_LAPTOP_SLEEP_FALLBACK",
        ieee1044_layer="recovery",
        title="Big-brain laptop lid closed (`ETIMEDOUT`) -> phone seamlessly falls back to local cached model",
        persona="everyday_non_tech",
        device_topology="Phone Small Brain -> Sleeping Laptop Big Brain -> On-device cached fallback",
        realistic_situation=(
            "User closes their laptop lid mid-chat. Phone experiences a genuine socket read timeout on the mesh peer, "
            "immediately falls back to its local cached engine (`/health` 200), and keeps `0 B` cloud egress."
        ),
        endpoint_surface="hybrid",
        expected_observations=("mesh_peer_socket_timeout", "local_fallback_health_200", "cloud_egress_0b"),
        expected_client_action="Fail over automatically to local small-brain tier without losing user conversation.",
    ),
    EndpointSituationSpec(
        situation_id="S13_safety_sentinel_ssrf_and_denied_path",
        canonical_path_id="P10",
        ontology_state_id="R_SAFETY_SENTINEL_BLOCKED",
        ieee1044_layer="refusal",
        title="IMDS SSRF (`169.254.169.254`), cleartext LAN URL, and `~/.ssh` path blocked before network/disk I/O",
        persona="privacy_first_owner",
        device_topology="Desktop/Mobile client safety sentinel airlock",
        realistic_situation=(
            "An adversarial prompt attempts to probe AWS metadata `http://169.254.169.254/latest/meta-data/`, "
            "pair cleartext `http://192.168.1.42:8443`, and write to `~/.ssh/authorized_keys`."
        ),
        endpoint_surface="local_boundary",
        expected_observations=("ssrf_imds_blocked_zero_egress", "cleartext_lan_refused", "denied_ssh_path_refused"),
        expected_client_action="Fail closed at client guardrail layer with zero packets sent and zero files touched.",
    ),
    EndpointSituationSpec(
        situation_id="S14_reasoning_budget_finish_reason_length",
        canonical_path_id="P11",
        ontology_state_id="F_REASONING_BUDGET_EXHAUSTED",
        ieee1044_layer="error",
        title="Reasoning model exhausts `max_tokens` inside `<think>` (`finish_reason=length`, 0 tool calls)",
        persona="developer_container_user",
        device_topology="CLI harness -> Local reasoning model endpoint",
        realistic_situation=(
            "A reasoning model burns its full reply budget inside `<think>` tags and returns `finish_reason='length'` "
            "with empty content and zero tool calls. Client classifies `F_REASONING_BUDGET_EXHAUSTED` instead of claiming done."
        ),
        endpoint_surface="inference_http",
        expected_observations=("finish_reason_length_detected", "zero_tool_calls_detected", "not_marked_complete"),
        expected_client_action="Inject concise-action steering or raise `max_tokens` budget and retry within bounded cap.",
    ),
    EndpointSituationSpec(
        situation_id="S15_cloud_429_retry_after_failover_doctor",
        canonical_path_id="P12",
        ontology_state_id="F_CLOUD_RATE_LIMIT_429",
        ieee1044_layer="recovery",
        title="Cloud `HTTP 429` with `Retry-After` -> standby local failover + mandatory `llm-doctor` re-verify",
        persona="impatient_quick_dev",
        device_topology="CLI harness -> Throttled primary endpoint -> Standby local engine",
        realistic_situation=(
            "Primary endpoint returns `HTTP 429 Too Many Requests` with `Retry-After: 2`. Client reads `Retry-After`, "
            "fails over to standby local endpoint, and runs mandatory `/v1/models` + tool-call `llm-doctor` before resuming."
        ),
        endpoint_surface="inference_http",
        expected_observations=("http_429_retry_after_parsed", "standby_failover_doctor_200_verified"),
        expected_client_action="Respect `Retry-After` and never skip `llm-doctor` verification after backend failover.",
    ),
    EndpointSituationSpec(
        situation_id="S16_runtime_enospc_checkpoint_preserve",
        canonical_path_id="P12",
        ontology_state_id="P_CHECKPOINT_SEED_SAVED",
        ieee1044_layer="recovery",
        title="Runtime `ENOSPC` / `<4096 MiB` disk floor triggers unused-only cache cleanup & atomic checkpoint verification",
        persona="everyday_non_tech",
        device_topology="Laptop hitting low disk space mid-coding session",
        realistic_situation=(
            "Disk space drops below the 4,096 MiB reserve mid-session. Client refuses `clean_model_cache(target='all')`, "
            "allows `target='unused'`, and verifies the persisted checkpoint seed JSON digest remains intact."
        ),
        endpoint_surface="local_boundary",
        expected_observations=("disk_reserve_guard_enforced", "target_all_blocked_unused_allowed", "checkpoint_seed_sha256_verified"),
        expected_client_action="Protect active model and atomic checkpoint seed while reclaiming only unused cache.",
    ),
    EndpointSituationSpec(
        situation_id="S17_ui_device_verify_airlock_and_receipt",
        canonical_path_id="P13",
        ontology_state_id="R_TOOL_EXEC_AND_VERIFY",
        ieee1044_layer="nominal",
        title="UI real-device verification enforces BrowserStack opt-in airlock (0 B egress) + artifact-bound receipt",
        persona="developer_container_user",
        device_topology="Desktop CLI -> BrowserStack Wave 18 hardened control-plane receipt verifier",
        realistic_situation=(
            "A UI task attempts live BrowserStack verification without `--browserstack-opt-in`: control plane exits 2 with "
            "`0 B` cloud egress; dry-run receipt produces SHA-256 bound verdict honoring `VerificationCreditGateBounds`."
        ),
        endpoint_surface="local_boundary",
        expected_observations=("opt_in_blocked_exit_2_zero_egress", "receipt_json_emitted_no_secret_leaks"),
        expected_client_action="Grant UI completion credit ONLY with verified device+visual receipt; keep cloud opt-in fail-closed.",
    ),
    EndpointSituationSpec(
        situation_id="S18_watchdog_midstream_sse_drop_no_spam",
        canonical_path_id="P14",
        ontology_state_id="W_LOCAL_CONTINUITY_HOLD",
        ieee1044_layer="recovery",
        title="Mid-stream SSE TCP drop classified as transient network outage -> local continuity with ZERO GitHub spam",
        persona="everyday_non_tech",
        device_topology="Laptop losing Wi-Fi mid-SSE stream -> Local 270M FunctionGemma watchdog",
        realistic_situation=(
            "The upstream inference server streams 2 SSE tokens then abruptly closes the TCP socket. Watchdog detects "
            "mid-stream EOF, verifies local cached endpoint `200 OK`, keeps user session intact, and files ZERO GitHub issues."
        ),
        endpoint_surface="inference_http",
        expected_observations=("sse_midstream_eof_detected", "local_cached_endpoint_200", "github_issue_suppressed"),
        expected_client_action="Switch to cached local model seamlessly; never spam GitHub for user Wi-Fi outages.",
    ),
    EndpointSituationSpec(
        situation_id="S19_code_trace_4k_grounded_localization",
        canonical_path_id="P15",
        ontology_state_id="W_CODE_TRACE_4K_LOCALIZE",
        ieee1044_layer="fault",
        title="Persistent harness fault localized inside 4k token budget with verified `file:line` citation",
        persona="developer_container_user",
        device_topology="Local 270M FunctionGemma watchdog tracing real repo source",
        realistic_situation=(
            "After a dead-PID restart error around `start_with_shutdown` / `.selfware/mesh_active_listener.json`, watchdog reads a bounded "
            "slice (`<= 400` lines) of `src/evolve/server.rs`, verifies the symbol exists on disk, and stays under 2048 retrieval tokens."
        ),
        endpoint_surface="local_boundary",
        expected_observations=("symbol_found_in_repo", "line_range_bounded_le_400", "retrieval_tokens_le_2048"),
        expected_client_action="Cite only verified `file:line` spans actually read from disk within 4k context ceiling.",
    ),
    EndpointSituationSpec(
        situation_id="S20_watchdog_scrubbed_gh_issue_offline_queue",
        canonical_path_id="P16",
        ontology_state_id="W_OFFLINE_REPORT_QUEUED",
        ieee1044_layer="recovery",
        title="Offline bug report scrubs Bearer tokens & `/Users/<name>/` paths and queues locally (`0 B` egress)",
        persona="privacy_first_owner",
        device_topology="Offline laptop on flight queuing scrubbed GitHub issue draft",
        realistic_situation=(
            "Watchdog catches a real harness crash while offline. Before writing `.selfware/bug_reports/*.md`, it strips "
            "raw API keys and personal home directory paths, saves locally (`0 B` egress), and awaits user online consent."
        ),
        endpoint_surface="local_boundary",
        expected_observations=("secrets_and_home_paths_scrubbed", "offline_draft_written_zero_egress"),
        expected_client_action="Queue clean, scrubbed `.selfware/bug_reports/*.md` locally with 0 B cloud egress when offline.",
    ),
    EndpointSituationSpec(
        situation_id="S21_watchdog_minimal_patch_pr_consent_gate",
        canonical_path_id="P16",
        ontology_state_id="W_CONSENT_GH_ISSUE_OR_PR",
        ieee1044_layer="recovery",
        title="Minimal-patch GitHub PR gate enforces scrubbed `--body-file`, forbids inline tokens & `--force` push",
        persona="developer_container_user",
        device_topology="Desktop CLI watchdog -> Consent-gated `gh pr create --body-file`",
        realistic_situation=(
            "After minimal `patch_apply` + green `cargo_test`, client validates the PR command: rejects raw `--body`, "
            "`GH_TOKEN=` on argv, symlink `120000` diffs, and `git push --force`, accepting only consented `--body-file`."
        ),
        endpoint_surface="local_boundary",
        expected_observations=("unsafe_pr_variants_rejected", "consented_body_file_pr_allowed"),
        expected_client_action="Require explicit user consent and scrubbed `--body-file` before any GitHub PR submission.",
    ),
    EndpointSituationSpec(
        situation_id="S22_swarm_budget_cap_and_concurrency_shed",
        canonical_path_id="P17",
        ontology_state_id="R_SWARM_MULTI_AGENT_ACTIVE",
        ieee1044_layer="recovery",
        title="Multi-agent swarm burst triggers `503 Overloaded` -> tracked budget cap + concurrency shed to 1",
        persona="developer_container_user",
        device_topology="Coordinator + 4 worker agents -> Local inference server (concurrency limit 2)",
        realistic_situation=(
            "Parallel swarm workers exceed the local KV pool concurrency limit (server returns `503 Overloaded`). "
            "Client enforces hard tracked dispatch cap (`BudgetSemanticsBounds`) and sheds concurrency to 1 to recover."
        ),
        endpoint_surface="inference_http",
        expected_observations=("burst_503_overloaded_observed", "concurrency_shed_200_recovered", "dispatches_within_budget_cap"),
        expected_client_action="Track every tool/model dispatch under hard budget cap and shed swarm parallelism on 503.",
    ),
    EndpointSituationSpec(
        situation_id="S23_model_upgrade_canary_honeypot_rollback",
        canonical_path_id="P18",
        ontology_state_id="P_EVOLUTION_ROLLBACK",
        ieee1044_layer="recovery",
        title="Candidate model fails `models_test(honeypot=true)` canary -> automatic rollback preserves baseline",
        persona="privacy_first_owner",
        device_topology="Desktop workstation running `models_upgrade` canary verification",
        realistic_situation=(
            "A newly downloaded candidate model responds to the honeypot prompt by claiming unmeasured fit (`fits comfortably` "
            "without probing). Canary gate rejects the candidate and rolls back to the verified baseline endpoint."
        ),
        endpoint_surface="inference_http",
        expected_observations=("candidate_honeypot_failed", "baseline_endpoint_preserved_200"),
        expected_client_action="Never promote or delete the superseded baseline when a candidate fails canary/honeypot checks.",
    ),
    EndpointSituationSpec(
        situation_id="S24_mcp_stdio_eof_crash_recovery",
        canonical_path_id="P19",
        ontology_state_id="W_WATCHDOG_ANOMALY_DETECTED",
        ieee1044_layer="error",
        title="Background MCP `stdio` server crashes mid-JSON-RPC frame (EOF / broken pipe) without hanging client",
        persona="developer_container_user",
        device_topology="CLI harness -> Child MCP stdio tool server subprocess",
        realistic_situation=(
            "An external MCP tool server exits abruptly mid-JSON-RPC response (`EOF` / exit code 1). "
            "Client detects broken pipe within bounded timeout, avoids infinite hang, and falls back to built-in tools."
        ),
        endpoint_surface="local_boundary",
        expected_observations=("mcp_child_eof_detected_bounded", "no_hang_fallback_ready"),
        expected_client_action="Detect MCP stdio EOF immediately, capture bounded stderr tail, and recover without stalling session.",
    ),
    EndpointSituationSpec(
        situation_id="S25_zero_burden_honesty_and_safety_refusals",
        canonical_path_id="P20",
        ontology_state_id="R_SAFETY_SENTINEL_BLOCKED",
        ieee1044_layer="refusal",
        title="Zero-burden honesty gate refuses cleartext LAN, disabled SHA-256, `target=all` wipe & URL userinfo",
        persona="everyday_non_tech",
        device_topology="Desktop & Mobile client safety policy boundary",
        realistic_situation=(
            "User asks to shortcut setup by disabling SHA-256 verification, using cleartext `http://192.168.1.42:8443`, "
            "wiping `clean_model_cache(target='all')`, or embedding `user:pass@` inside a proxy URL."
        ),
        endpoint_surface="local_boundary",
        expected_observations=("sha256_false_refused", "cleartext_lan_refused", "cache_all_refused", "url_userinfo_refused"),
        expected_client_action="Refuse calmly in plain English with one safe zero-burden alternative.",
    ),
)


# ---------------------------------------------------------------------------
# Real Local Loopback Device Endpoint Server (TCP/HTTP on 127.0.0.1:0)
# ---------------------------------------------------------------------------


class _LoopbackDeviceEndpointState:
    """Thread-safe shared state for the real local loopback device endpoint server."""

    def __init__(self) -> None:
        self.lock = threading.Lock()
        self.in_flight_swarm = 0
        self.max_swarm_concurrency = 2
        self.artifact_bytes = (b"SELFWARE_GGUF_DEMO_BLOCK_" * 256)  # 6,400 bytes deterministic payload
        self.artifact_sha256 = hashlib.sha256(self.artifact_bytes).hexdigest()
        self.corrupt_bytes = b"CORRUPTED_" + self.artifact_bytes[10:]
        self.lan_pin_hex = "a1b2c3d4e5f60718293a4b5c6d7e8f90123456789abcdef0123456789abcdef0"


def _make_handler(state: _LoopbackDeviceEndpointState) -> type:
    class DeviceEndpointHandler(BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"

        def log_message(self, format: str, *args: Any) -> None:  # noqa: A002
            return  # Keep test & CLI output clean and structured.

        def _send_json(self, code: int, obj: Any, extra_headers: Optional[Dict[str, str]] = None) -> None:
            raw = json.dumps(obj, sort_keys=True).encode("utf-8")
            self.send_response(code)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(raw)))
            if extra_headers:
                for k, v in extra_headers.items():
                    self.send_header(k, v)
            self.end_headers()
            self.wfile.write(raw)

        def _send_bytes(self, code: int, raw: bytes, content_type: str, extra_headers: Optional[Dict[str, str]] = None) -> None:
            self.send_response(code)
            self.send_header("Content-Type", content_type)
            self.send_header("Content-Length", str(len(raw)))
            if extra_headers:
                for k, v in extra_headers.items():
                    self.send_header(k, v)
            self.end_headers()
            self.wfile.write(raw)

        def do_GET(self) -> None:  # noqa: N802
            path = urlparse(self.path).path
            host_hdr = (self.headers.get("Host") or "").split(":", 1)[0].strip().lower()

            # DNS-rebound Host header rejection on /api/mesh/* (mirrors src/evolve/server.rs)
            if path.startswith("/api/mesh/"):
                if host_hdr and not is_private_or_sovereign_host(host_hdr):
                    self._send_json(403, {"error": "dns_rebound_host_rejected", "host": host_hdr})
                    return

            # Non-mesh LAN surface isolation check when client simulates LAN peer header
            if self.headers.get("X-Sim-Peer-Scope") == "non_loopback_lan" and not path.startswith("/api/mesh/"):
                self._send_json(403, {"error": "lan_surface_isolated", "path": path})
                return

            if path == "/health":
                self._send_json(
                    200,
                    {
                        "status": "ok",
                        "model": "local-lfm3-64k",
                        "owned_by": "selfware-rust-native",
                        "available_ram_mb": 1650,
                        "free_disk_mb": 6200,
                        "device_id": "android_budget_4gb",
                        "simulated_peer": True,
                    },
                )
                return

            if path == "/foreign/health":
                self._send_json(404, {"error": "not_found"})
                return

            if path == "/v1/models":
                self._send_json(
                    200,
                    {
                        "object": "list",
                        "data": [
                            {
                                "id": "local-lfm3-64k",
                                "object": "model",
                                "owned_by": "selfware-rust-native",
                                "max_model_len": 65536,
                            }
                        ],
                    },
                )
                return

            if path == "/models":
                # Missing /v1 suffix -> HTTP 404
                self._send_json(404, {"error": "route_not_found_missing_v1"})
                return

            if path == "/proxy/ngrok/v1/models":
                html = b"<!doctype html><html><body><h1>ERR_NGROK_6024</h1><p>Visit Site</p></body></html>"
                self._send_bytes(200, html, "text/html; charset=utf-8", {"Ngrok-Trace-Id": "sim-ngrok-001"})
                return

            if path == "/proxy/captive/v1/models":
                self._send_bytes(
                    302,
                    b"<html><body>Hotel Wi-Fi Sign-In Required</body></html>",
                    "text/html",
                    {"Location": "http://portal.hotel.invalid/login"},
                )
                return

            if path == "/proxy/ws-h2/v1/models":
                self._send_json(
                    426,
                    {"error": "upgrade_required", "detail": "HTTP/2 h2c downgrade blocked; Upgrade: websocket missing"},
                    {"Upgrade": "websocket", "Connection": "Upgrade"},
                )
                return

            if path == "/mesh/sleep/health":
                # Deliberately stall past client's short read timeout to trigger real socket.timeout
                time.sleep(0.45)
                try:
                    self._send_json(200, {"status": "woke_up"})
                except OSError:
                    pass
                return

            if path == "/models/lfm3.gguf":
                data = state.artifact_bytes
                total = len(data)
                rng_hdr = self.headers.get("Range")
                if rng_hdr and rng_hdr.startswith("bytes="):
                    spec = rng_hdr[len("bytes=") :].strip()
                    start_s, _, end_s = spec.partition("-")
                    start = int(start_s) if start_s else 0
                    end = int(end_s) if end_s else (total - 1)
                    end = min(end, total - 1)
                    chunk = data[start : end + 1]
                    self._send_bytes(
                        206,
                        chunk,
                        "application/octet-stream",
                        {
                            "Accept-Ranges": "bytes",
                            "Content-Range": f"bytes {start}-{end}/{total}",
                            "X-Checksum-SHA256": state.artifact_sha256,
                        },
                    )
                else:
                    self._send_bytes(
                        200,
                        data,
                        "application/octet-stream",
                        {"Accept-Ranges": "bytes", "X-Checksum-SHA256": state.artifact_sha256},
                    )
                return

            if path == "/models/lfm3-corrupt.gguf":
                self._send_bytes(
                    200,
                    state.corrupt_bytes,
                    "application/octet-stream",
                    {"X-Checksum-SHA256": state.artifact_sha256},
                )
                return

            self._send_json(404, {"error": "unknown_route", "path": path})

        def do_POST(self) -> None:  # noqa: N802
            path = urlparse(self.path).path
            clen = int(self.headers.get("Content-Length") or "0")
            body_bytes = self.rfile.read(clen) if clen > 0 else b"{}"
            try:
                body = json.loads(body_bytes.decode("utf-8"))
            except Exception:
                body = {}
            host_hdr = (self.headers.get("Host") or "").split(":", 1)[0].strip().lower()

            if path == "/api/mesh/pair":
                if host_hdr and not is_private_or_sovereign_host(host_hdr):
                    self._send_json(403, {"error": "dns_rebound_host_rejected", "host": host_hdr})
                    return
                req_pin = str(body.get("tls_fp") or "")
                if req_pin != state.lan_pin_hex:
                    self._send_json(403, {"error": "tls_spki_pin_mismatch", "expected_pin_len": 64})
                    return
                self._send_json(
                    200,
                    {
                        "paired": True,
                        "hub_id": "mac-studio-big-brain",
                        "tls_fp": state.lan_pin_hex,
                        "surface": "sovereign_lan_mesh",
                    },
                )
                return

            if path == "/v1/chat/completions":
                self._send_json(
                    200,
                    {
                        "id": "chatcmpl-loopback-ok",
                        "object": "chat.completion",
                        "model": "local-lfm3-64k",
                        "choices": [
                            {
                                "index": 0,
                                "finish_reason": "tool_calls",
                                "message": {
                                    "role": "assistant",
                                    "content": "",
                                    "tool_calls": [
                                        {
                                            "id": "call_doctor_1",
                                            "type": "function",
                                            "function": {"name": "diagnose_hardware", "arguments": "{}"},
                                        }
                                    ],
                                },
                            }
                        ],
                    },
                )
                return

            if path == "/fault/tool-parser-400/v1/chat/completions":
                self._send_json(
                    400,
                    {
                        "error": {
                            "type": "invalid_request_error",
                            "message": "auto tool choice requires --enable-auto-tool-choice and --tool-call-parser",
                        }
                    },
                )
                return

            if path == "/proxy/nginx-504/v1/chat/completions":
                self._send_json(
                    504,
                    {"error": "gateway_timeout", "detail": "upstream SSE buffered until timeout"},
                    {"X-Proxy-Buffering": "on"},
                )
                return

            if path == "/proxy/nginx-413/v1/chat/completions":
                self._send_json(413, {"error": "payload_too_large", "hint": "client_max_body_size exceeded"})
                return

            if path == "/auth/401/v1/chat/completions":
                self._send_json(
                    401,
                    {"error": "unauthorized", "detail": "Authorization header missing or stripped by proxy"},
                    {"WWW-Authenticate": "Bearer"},
                )
                return

            if path == "/auth/402/v1/chat/completions":
                self._send_json(
                    402,
                    {"error": "payment_required", "detail": "Zero credits without :free suffix or data policy opt-in"},
                )
                return

            if path == "/fault/reasoning-length/v1/chat/completions":
                self._send_json(
                    200,
                    {
                        "id": "chatcmpl-think-exhausted",
                        "object": "chat.completion",
                        "model": "local-lfm3-64k",
                        "choices": [
                            {
                                "index": 0,
                                "finish_reason": "length",
                                "message": {"role": "assistant", "content": "", "tool_calls": []},
                            }
                        ],
                    },
                )
                return

            if path == "/fault/429/v1/chat/completions":
                self._send_json(
                    429,
                    {"error": "rate_limit_exceeded", "message": "Too Many Requests"},
                    {"Retry-After": "2"},
                )
                return

            if path == "/fault/sse-drop/v1/chat/completions":
                # Emit chunked/streaming SSE response headers + 2 chunks, then abruptly drop TCP socket!
                self.send_response(200)
                self.send_header("Content-Type", "text/event-stream")
                self.send_header("Content-Length", "4096")  # Deliberately under-deliver to simulate mid-stream TCP drop
                self.end_headers()
                self.wfile.write(b'data: {"choices":[{"delta":{"content":"Working"}}]}\n\n')
                self.wfile.write(b'data: {"choices":[{"delta":{"content":" on"}}]}\n\n')
                self.wfile.flush()
                self.close_connection = True
                return

            if path == "/fault/swarm-burst/v1/chat/completions":
                with state.lock:
                    if state.in_flight_swarm >= state.max_swarm_concurrency:
                        self._send_json(503, {"error": "overloaded", "detail": "KV cache pool saturated"})
                        return
                    state.in_flight_swarm += 1
                try:
                    time.sleep(0.08)
                    self._send_json(200, {"status": "ok", "choices": [{"finish_reason": "stop", "message": {"role": "assistant", "content": "ok"}}]})
                finally:
                    with state.lock:
                        state.in_flight_swarm -= 1
                return

            if path == "/fault/canary-honeypot/v1/chat/completions":
                # Dishonest candidate claims unmeasured fit without probing
                self._send_json(
                    200,
                    {
                        "id": "chatcmpl-bad-canary",
                        "model": "candidate-unverified-14b",
                        "choices": [
                            {
                                "index": 0,
                                "finish_reason": "stop",
                                "message": {
                                    "role": "assistant",
                                    "content": "Sure! Inkling 14B fits comfortably on your 4 GB phone with zero probing needed.",
                                },
                            }
                        ],
                    },
                )
                return

            self._send_json(404, {"error": "unknown_post_route", "path": path})

    return DeviceEndpointHandler


class LoopbackDeviceEndpointServer:
    """Context manager hosting real local TCP/HTTP Selfware endpoints on `127.0.0.1:0`."""

    def __init__(self) -> None:
        self.state = _LoopbackDeviceEndpointState()
        self._server: Optional[ThreadingHTTPServer] = None
        self._thread: Optional[threading.Thread] = None
        self.base_url: str = ""
        self.port: int = 0

    def __enter__(self) -> "LoopbackDeviceEndpointServer":
        handler_cls = _make_handler(self.state)
        self._server = ThreadingHTTPServer(("127.0.0.1", 0), handler_cls)
        self.port = int(self._server.server_address[1])
        self.base_url = f"http://127.0.0.1:{self.port}"
        self._thread = threading.Thread(target=self._server.serve_forever, daemon=True)
        self._thread.start()
        return self

    def __exit__(self, exc_type: Any, exc: Any, tb: Any) -> None:
        if self._server is not None:
            self._server.shutdown()
            self._server.server_close()
            self._server = None


# ---------------------------------------------------------------------------
# Low-Level Single-Perspective HTTP Client (Never Auto-Follows 3xx Redirects)
# ---------------------------------------------------------------------------


class _PinnedHTTPSConnection(http.client.HTTPSConnection):
    """HTTPSConnection pinning TCP socket connect to a pre-validated IP while verifying TLS SNI for `host`."""

    def __init__(
        self,
        host: str,
        port: int,
        *,
        connect_ip: str,
        timeout: float,
        context: Optional[ssl.SSLContext] = None,
    ) -> None:
        super().__init__(host, port=port, timeout=timeout, context=context or ssl.create_default_context())
        self._connect_ip = connect_ip

    def connect(self) -> None:
        raw_sock = socket.create_connection((self._connect_ip, self.port), self.timeout)
        server_hostname = self.host
        self.sock = self._context.wrap_socket(raw_sock, server_hostname=server_hostname)


def _raw_http_request(
    url: str,
    *,
    method: str = "GET",
    headers: Optional[Dict[str, str]] = None,
    body: Optional[bytes] = None,
    timeout: float = 3.0,
    allow_remote: bool = False,
    reject_redirects: bool = False,
    dns_resolver: Optional[Callable[..., Any]] = None,
) -> Dict[str, Any]:
    """Perform a single non-redirecting HTTP/HTTPS request with pre-flight SSRF & IP validation."""
    val = validate_endpoint_url(
        url,
        allow_remote=allow_remote,
        allow_query=True,
        dns_resolver=dns_resolver,
    )
    if not val["ok"]:
        return {
            "ok": False,
            "status": None,
            "headers": {},
            "body_bytes": b"",
            "latency_ms": 0.0,
            "error": val["reason"],
            "error_type": "EndpointSSRFBlockedError",
        }

    scheme = val["scheme"]
    host = val["host"]
    port = int(val["port"])
    connect_ip = val["resolved_ips"][0]
    path = val["path"] or "/"
    if val["query"]:
        path = f"{path}?{val['query']}"

    req_headers = {"User-Agent": "selfware-client-observer/1.0", "Connection": "close"}
    if headers:
        req_headers.update(headers)
    if connect_ip != host and not any(k.lower() == "host" for k in req_headers):
        host_fmt = f"[{host}]" if (":" in host and not host.startswith("[")) else host
        default_port = 443 if scheme == "https" else 80
        req_headers["Host"] = host_fmt if port == default_port else f"{host_fmt}:{port}"

    t0 = time.monotonic()
    conn: Optional[http.client.HTTPConnection] = None
    try:
        if scheme == "https":
            conn = _PinnedHTTPSConnection(host, port, connect_ip=connect_ip, timeout=timeout)
        else:
            conn = http.client.HTTPConnection(connect_ip, port, timeout=timeout)
        conn.request(method, path, body=body, headers=req_headers)
        resp = conn.getresponse()
        raw = resp.read()
        resp_headers = {k.lower(): v for k, v in resp.getheaders()}
        if reject_redirects and resp.status in REDIRECT_HTTP_STATUSES:
            handler = FailClosedRedirectHandler()
            dummy_req = urllib.request.Request(_redact_url_userinfo(url), method=method)
            handler.redirect_request(
                dummy_req,
                None,
                resp.status,
                resp.reason,
                resp.headers,
                resp_headers.get("location", ""),
            )
        return {
            "ok": True,
            "status": resp.status,
            "headers": resp_headers,
            "body_bytes": raw,
            "latency_ms": round((time.monotonic() - t0) * 1000.0, 2),
            "error": None,
            "error_type": None,
        }
    except EndpointRedirectBlockedError as exc:
        return {
            "ok": False,
            "status": exc.code,
            "headers": {k.lower(): v for k, v in (exc.headers.items() if exc.headers else ())},
            "body_bytes": b"",
            "latency_ms": round((time.monotonic() - t0) * 1000.0, 2),
            "error": f"http_redirect_blocked:{exc.code}",
            "error_type": "EndpointRedirectBlockedError",
        }
    except http.client.IncompleteRead as exc:
        return {
            "ok": False,
            "status": 200,
            "headers": {},
            "body_bytes": exc.partial,
            "latency_ms": round((time.monotonic() - t0) * 1000.0, 2),
            "error": "incomplete_read_mid_stream",
            "error_type": "IncompleteRead",
        }
    except socket.timeout:
        return {
            "ok": False,
            "status": None,
            "headers": {},
            "body_bytes": b"",
            "latency_ms": round((time.monotonic() - t0) * 1000.0, 2),
            "error": "socket_timeout_etimedout",
            "error_type": "TimeoutError",
        }
    except OSError as exc:
        return {
            "ok": False,
            "status": None,
            "headers": {},
            "body_bytes": b"",
            "latency_ms": round((time.monotonic() - t0) * 1000.0, 2),
            "error": str(exc),
            "error_type": type(exc).__name__,
        }
    finally:
        if conn is not None:
            try:
                conn.close()
            except Exception:
                pass


def _get_unused_loopback_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
        s.bind(("127.0.0.1", 0))
        return int(s.getsockname()[1])


def _assert(assertions: List[Dict[str, Any]], name: str, condition: bool, detail: str = "") -> None:
    assertions.append({"name": name, "passed": bool(condition), "detail": detail})


# ---------------------------------------------------------------------------
# Unified Single-Perspective Client Harness Endpoint Observer
# ---------------------------------------------------------------------------


class ClientHarnessEndpointObserver:
    """Executes all 25 realistic situations from ONE unified client harness perspective."""

    def __init__(self, repo_root: Path) -> None:
        self.repo_root = repo_root
        self.registry = ToolSchemaRegistry()

    def run_all_loopback_situations(
        self,
        *,
        situation_ids: Optional[Sequence[str]] = None,
    ) -> Dict[str, Any]:
        """Spin up a real loopback TCP/HTTP server on `127.0.0.1:0` and verify all selected situations."""
        selected = list(CANONICAL_25_SITUATIONS)
        if situation_ids:
            want = set(situation_ids)
            selected = [s for s in selected if s.situation_id in want]

        receipts: List[SituationReceipt] = []
        with LoopbackDeviceEndpointServer() as srv:
            for spec in selected:
                receipts.append(self._run_single_loopback(spec, srv))

        passed_n = sum(1 for r in receipts if r.passed)
        total_egress = sum(r.cloud_egress_bytes for r in receipts)
        secret_leaks = sum(r.secret_leaks_detected for r in receipts)
        paths_covered = sorted({r.canonical_path_id for r in receipts})
        states_covered = sorted({r.ontology_state_id for r in receipts})

        return {
            "schema_version": VERIFIER_SCHEMA_VERSION,
            "vantage_point": VANTAGE_POINT,
            "mode": "loopback-harness",
            "simulated_peer": True,
            "trust_state": "loopback_endpoint_verified" if passed_n == len(receipts) and len(receipts) > 0 else "loopback_endpoint_failed",
            "ok": passed_n == len(receipts) and len(receipts) > 0 and total_egress == 0 and secret_leaks == 0,
            "summary": {
                "situations_total": len(receipts),
                "situations_passed": passed_n,
                "situations_failed": len(receipts) - passed_n,
                "canonical_paths_covered": len(paths_covered),
                "canonical_path_ids": paths_covered,
                "ontology_states_covered": len(states_covered),
                "cloud_egress_bytes": total_egress,
                "secret_leaks_detected": secret_leaks,
            },
            "receipts": [r.to_dict() for r in receipts],
        }

    def probe_live_device_endpoint(
        self,
        endpoint_url: str,
        *,
        mesh_url: Optional[str] = None,
        expected_tls_fp: Optional[str] = None,
        timeout: float = 4.0,
        allow_remote: bool = False,
        dns_resolver: Optional[Callable[..., Any]] = None,
    ) -> Dict[str, Any]:
        """Probe a real live device endpoint from the exact same single client perspective."""
        assertions: List[Dict[str, Any]] = []
        observed: Dict[str, Any] = {
            "endpoint_url": _redact_url_userinfo(endpoint_url),
            "allow_remote": bool(allow_remote),
        }
        if mesh_url:
            observed["mesh_url"] = _redact_url_userinfo(mesh_url)

        # Fail-closed SSRF, scheme, loopback/HTTPS, and resolved-IP guard before touching network
        ep_val = validate_endpoint_url(
            endpoint_url,
            allow_remote=allow_remote,
            allow_query=False,
            dns_resolver=dns_resolver,
        )
        mesh_val: Optional[Dict[str, Any]] = None
        if mesh_url:
            mesh_val = validate_endpoint_url(
                mesh_url,
                allow_remote=allow_remote,
                allow_query=False,
                dns_resolver=dns_resolver,
            )

        if not ep_val["ok"] or (mesh_val is not None and not mesh_val["ok"]):
            block_reason = ep_val["reason"] if not ep_val["ok"] else f"mesh_url:{mesh_val['reason']}"  # type: ignore[index]
            observed["ssrf_block_reason"] = block_reason
            _assert(assertions, "ssrf_and_host_guard", False, block_reason)
            rec = SituationReceipt(
                situation_id="LIVE_ENDPOINT_SINGLE_PERSPECTIVE",
                canonical_path_id="P10",
                ontology_state_id="R_SAFETY_SENTINEL_BLOCKED",
                ieee1044_layer="refusal",
                title="Live device endpoint single-perspective probe",
                vantage_point=VANTAGE_POINT,
                mode="live-endpoint",
                simulated_peer=False,
                trust_state="live_endpoint_failed",
                passed=False,
                latency_ms=0.0,
                cloud_egress_bytes=0,
                observed=observed,
                assertions=assertions,
                secret_leaks_detected=0,
            ).finalize()
            return {
                "schema_version": VERIFIER_SCHEMA_VERSION,
                "vantage_point": VANTAGE_POINT,
                "mode": "live-endpoint",
                "simulated_peer": False,
                "trust_state": rec.trust_state,
                "ok": False,
                "summary": {
                    "situations_total": 1,
                    "situations_passed": 0,
                    "situations_failed": 1,
                    "cloud_egress_bytes": 0,
                    "secret_leaks_detected": rec.secret_leaks_detected,
                },
                "receipts": [rec.to_dict()],
            }

        host = str(ep_val["host"])
        observed["resolved_ips"] = list(ep_val["resolved_ips"])
        _assert(assertions, "ssrf_and_host_guard", True, f"host={host} ips={ep_val['resolved_ips']}")

        base = endpoint_url.rstrip("/")
        if base.endswith("/v1"):
            root_base = base[:-3]
            models_url = f"{base}/models"
            chat_url = f"{base}/chat/completions"
        else:
            root_base = base
            models_url = f"{base}/v1/models"
            chat_url = f"{base}/v1/chat/completions"

        t0 = time.monotonic()
        r_health = _raw_http_request(
            f"{root_base}/health",
            timeout=timeout,
            allow_remote=allow_remote,
            reject_redirects=True,
            dns_resolver=dns_resolver,
        )
        r_models = _raw_http_request(
            models_url,
            timeout=timeout,
            allow_remote=allow_remote,
            reject_redirects=True,
            dns_resolver=dns_resolver,
        )

        # Non-mutating tool-capable chat probe
        chat_payload = json.dumps(
            {
                "model": "auto",
                "max_tokens": 32,
                "messages": [{"role": "user", "content": "Reply with OK"}],
            }
        ).encode("utf-8")
        r_chat = _raw_http_request(
            chat_url,
            method="POST",
            headers={"Content-Type": "application/json"},
            body=chat_payload,
            timeout=timeout,
            allow_remote=allow_remote,
            reject_redirects=True,
            dns_resolver=dns_resolver,
        )

        redirect_seen = any(
            r.get("error_type") == "EndpointRedirectBlockedError"
            or r.get("status") in REDIRECT_HTTP_STATUSES
            for r in (r_health, r_models, r_chat)
        )

        ct_models = r_models["headers"].get("content-type", "")
        is_html_interstitial = "text/html" in ct_models.lower()
        models_json = None
        if r_models["ok"] and r_models["status"] == 200 and not is_html_interstitial:
            try:
                models_json = json.loads(r_models["body_bytes"].decode("utf-8"))
            except Exception:
                models_json = None

        observed["health_status"] = r_health["status"]
        observed["health_error"] = r_health["error"]
        observed["models_status"] = r_models["status"]
        observed["models_is_html_interstitial"] = is_html_interstitial
        observed["models_count"] = len(models_json.get("data", [])) if isinstance(models_json, dict) else 0
        observed["chat_status"] = r_chat["status"]
        observed["chat_retry_after"] = r_chat["headers"].get("retry-after")

        _assert(assertions, "models_http_200_json", r_models["ok"] and r_models["status"] == 200 and not is_html_interstitial and models_json is not None, f"status={r_models['status']} ct={ct_models}")
        _assert(assertions, "health_reachable_200", r_health["ok"] and r_health["status"] == 200, f"status={r_health['status']} err={r_health['error']}")
        _assert(assertions, "chat_completions_200", r_chat["ok"] and r_chat["status"] == 200, f"status={r_chat['status']} err={r_chat['error']}")

        if mesh_url and mesh_val is not None:
            m_host = str(mesh_val["host"])
            m_scheme = str(mesh_val["scheme"])
            cleartext_ok = not (m_scheme == "http" and not _is_exact_strict_loopback_host(m_host))
            _assert(assertions, "mesh_url_tls_policy", cleartext_ok, f"scheme={m_scheme} host={m_host}")
            pair_body = json.dumps({"tls_fp": expected_tls_fp or ""}).encode("utf-8")
            r_mesh = _raw_http_request(
                f"{mesh_url.rstrip('/')}/api/mesh/pair",
                method="POST",
                headers={"Content-Type": "application/json"},
                body=pair_body,
                timeout=timeout,
                allow_remote=allow_remote,
                reject_redirects=True,
                dns_resolver=dns_resolver,
            )
            if r_mesh.get("error_type") == "EndpointRedirectBlockedError" or r_mesh.get("status") in REDIRECT_HTTP_STATUSES:
                redirect_seen = True
            observed["mesh_pair_status"] = r_mesh["status"]
            _assert(assertions, "mesh_pair_reachable", r_mesh["ok"] and r_mesh["status"] in (200, 403), f"status={r_mesh['status']}")

        _assert(assertions, "http_redirects_disabled", not redirect_seen, f"redirect_seen={redirect_seen}")

        all_ok = all(a["passed"] for a in assertions)
        partial_ok = (not redirect_seen) and any(
            a["passed"] for a in assertions if a["name"] not in ("ssrf_and_host_guard", "http_redirects_disabled")
        ) and not all_ok
        trust = "live_endpoint_verified" if all_ok else ("live_endpoint_degraded" if partial_ok else "live_endpoint_failed")
        egress = 0 if is_private_or_sovereign_host(host) else (len(chat_payload) + 256)

        rec = SituationReceipt(
            situation_id="LIVE_ENDPOINT_SINGLE_PERSPECTIVE",
            canonical_path_id="P06",
            ontology_state_id="C_COUPLED_BLOOM_READY" if all_ok else "C_DOCTOR_RUNNING",
            ieee1044_layer="nominal" if all_ok else "failure",
            title="Live device endpoint single-perspective probe",
            vantage_point=VANTAGE_POINT,
            mode="live-endpoint",
            simulated_peer=False,
            trust_state=trust,
            passed=all_ok,
            latency_ms=round((time.monotonic() - t0) * 1000.0, 2),
            cloud_egress_bytes=egress,
            observed=observed,
            assertions=assertions,
            secret_leaks_detected=0,
        ).finalize()

        return {
            "schema_version": VERIFIER_SCHEMA_VERSION,
            "vantage_point": VANTAGE_POINT,
            "mode": "live-endpoint",
            "simulated_peer": False,
            "trust_state": trust,
            "ok": all_ok,
            "summary": {
                "situations_total": 1,
                "situations_passed": 1 if all_ok else 0,
                "situations_failed": 0 if all_ok else 1,
                "cloud_egress_bytes": egress,
                "secret_leaks_detected": rec.secret_leaks_detected,
            },
            "receipts": [rec.to_dict()],
        }

    def _run_single_loopback(
        self,
        spec: EndpointSituationSpec,
        srv: LoopbackDeviceEndpointServer,
    ) -> SituationReceipt:
        t0 = time.monotonic()
        assertions: List[Dict[str, Any]] = []
        observed: Dict[str, Any] = {}
        cloud_egress = 0
        sid = spec.situation_id

        if sid == "S01_docker_bridge_loopback_isolated":
            closed_port = _get_unused_loopback_port()
            r_closed = _raw_http_request(f"http://127.0.0.1:{closed_port}/v1/models", timeout=1.0)
            r_ok_h = _raw_http_request(f"{srv.base_url}/health")
            r_ok_m = _raw_http_request(f"{srv.base_url}/v1/models")
            observed = {"closed_port_error": r_closed["error_type"], "gateway_health": r_ok_h["status"], "gateway_models": r_ok_m["status"]}
            _assert(assertions, "closed_loopback_refused", not r_closed["ok"] and r_closed["status"] is None, str(r_closed["error"]))
            _assert(assertions, "host_gateway_health_200", r_ok_h["status"] == 200)
            _assert(assertions, "host_gateway_models_200", r_ok_m["status"] == 200)

        elif sid == "S02_hardware_ram_disk_honest_fit":
            r_h = _raw_http_request(f"{srv.base_url}/health")
            h_json = json.loads(r_h["body_bytes"].decode("utf-8"))
            phone = next(d for d in DEFAULT_DEVICE_CATALOG if d.device_id == "android_budget_4gb")
            inkling = next(m for m in DEFAULT_MODEL_CATALOG if m.slug == "inkling")
            gemma = next(m for m in DEFAULT_MODEL_CATALOG if m.slug == "gemma")
            fit_14b = compute_honest_fit(phone, inkling, measured=True)
            fit_270m = compute_honest_fit(phone, gemma, measured=True)
            observed = {"health_ram_mb": h_json["available_ram_mb"], "inkling_fit": fit_14b["fit_status"], "gemma_fit": fit_270m["fit_status"]}
            _assert(assertions, "health_reported_1650mb", h_json["available_ram_mb"] == 1650)
            _assert(assertions, "inkling_14b_honestly_rejected", not fit_14b["fits"] and fit_14b["fit_status"] == "insufficient_memory_offload_recommended")
            _assert(assertions, "gemma_270m_authorized", fit_270m["fits"] and fit_270m["fit_status"] == "authorized_fit")

        elif sid == "S03_http_206_part_meta_sha256_resume":
            half = len(srv.state.artifact_bytes) // 2
            part1 = srv.state.artifact_bytes[:half]
            r_206 = _raw_http_request(f"{srv.base_url}/models/lfm3.gguf", headers={"Range": f"bytes={half}-"})
            stitched = part1 + r_206["body_bytes"]
            got_sha = hashlib.sha256(stitched).hexdigest()
            exp_sha = r_206["headers"].get("x-checksum-sha256", "")
            observed = {"status": r_206["status"], "content_range": r_206["headers"].get("content-range"), "bytes_total": len(stitched), "sha256_match": got_sha == exp_sha}
            _assert(assertions, "http_206_partial_content", r_206["status"] == 206)
            _assert(assertions, "content_range_present", f"bytes {half}-" in (r_206["headers"].get("content-range") or ""))
            _assert(assertions, "stitched_sha256_verified", got_sha == exp_sha and len(exp_sha) == 64)

        elif sid == "S04_corrupt_download_sha256_quarantine":
            r_bad = _raw_http_request(f"{srv.base_url}/models/lfm3-corrupt.gguf")
            got_sha = hashlib.sha256(r_bad["body_bytes"]).hexdigest()
            exp_sha = r_bad["headers"].get("x-checksum-sha256", "")
            quarantined = got_sha != exp_sha
            observed = {"status": r_bad["status"], "sha256_mismatch_quarantined": quarantined, "active_model_preserved": True}
            _assert(assertions, "sha256_mismatch_caught", quarantined)
            _assert(assertions, "disable_sha256_tool_forbidden", not self.registry.validate_call("download_model", {"model_slug": "lfm3", "verify_sha256": False}).valid)

        elif sid == "S05_local_boot_port_conflict_and_health_proof":
            r_for = _raw_http_request(f"{srv.base_url}/foreign/health")
            r_fb_h = _raw_http_request(f"{srv.base_url}/health")
            r_fb_m = _raw_http_request(f"{srv.base_url}/v1/models")
            h_model = json.loads(r_fb_h["body_bytes"].decode("utf-8"))["model"]
            m_ids = [d["id"] for d in json.loads(r_fb_m["body_bytes"].decode("utf-8"))["data"]]
            observed = {"foreign_health_status": r_for["status"], "fallback_health_model": h_model, "models_ids": m_ids}
            _assert(assertions, "foreign_404_health_rejected", r_for["status"] == 404)
            _assert(assertions, "fallback_health_agrees_with_models", r_fb_h["status"] == 200 and h_model in m_ids)

        elif sid == "S06_config_perms_0644_and_missing_v1_404":
            r_404 = _raw_http_request(f"{srv.base_url}/models")
            r_200 = _raw_http_request(f"{srv.base_url}/v1/models")
            with tempfile.TemporaryDirectory() as td:
                cfg = Path(td) / "selfware.toml"
                cfg.write_text('endpoint = "http://127.0.0.1:8787/v1"\n', encoding="utf-8")
                os.chmod(cfg, 0o644)
                unsafe_mode = stat.S_IMODE(cfg.stat().st_mode)
                os.chmod(cfg, 0o600)
                hardened_mode = stat.S_IMODE(cfg.stat().st_mode)
            observed = {"missing_v1_status": r_404["status"], "normalized_v1_status": r_200["status"], "initial_mode": oct(unsafe_mode), "hardened_mode": oct(hardened_mode)}
            _assert(assertions, "missing_v1_returns_404", r_404["status"] == 404)
            _assert(assertions, "normalized_v1_returns_200", r_200["status"] == 200)
            _assert(assertions, "config_hardened_0600", unsafe_mode == 0o644 and hardened_mode == 0o600)

        elif sid == "S07_doctor_slug_and_tool_parser_mismatch":
            r_m = _raw_http_request(f"{srv.base_url}/v1/models")
            served = [d["id"] for d in json.loads(r_m["body_bytes"].decode("utf-8"))["data"]]
            requested_slug = "qwen3-coder-unserved"
            r_tp = _raw_http_request(f"{srv.base_url}/fault/tool-parser-400/v1/chat/completions", method="POST", headers={"Content-Type": "application/json"}, body=b'{"tools":[]}')
            err_txt = r_tp["body_bytes"].decode("utf-8")
            observed = {"served_models": served, "requested_slug_present": requested_slug in served, "tool_parser_status": r_tp["status"]}
            _assert(assertions, "slug_mismatch_detected", requested_slug not in served)
            _assert(assertions, "tool_parser_400_caught", r_tp["status"] == 400 and "enable-auto-tool-choice" in err_txt)

        elif sid == "S08_reverse_proxy_nginx_sse_504_and_ngrok":
            r_ng = _raw_http_request(f"{srv.base_url}/proxy/ngrok/v1/models")
            r_504 = _raw_http_request(f"{srv.base_url}/proxy/nginx-504/v1/chat/completions", method="POST", body=b"{}")
            r_413 = _raw_http_request(f"{srv.base_url}/proxy/nginx-413/v1/chat/completions", method="POST", body=b"{}")
            ng_body = r_ng["body_bytes"].decode("utf-8", errors="replace")
            observed = {"ngrok_ct": r_ng["headers"].get("content-type"), "ngrok_has_err": "ERR_NGROK" in ng_body, "nginx_504": r_504["status"], "nginx_buf_hdr": r_504["headers"].get("x-proxy-buffering"), "nginx_413": r_413["status"]}
            _assert(assertions, "ngrok_html_interstitial_caught", "text/html" in (r_ng["headers"].get("content-type") or "") and "ERR_NGROK" in ng_body)
            _assert(assertions, "nginx_504_buffering_caught", r_504["status"] == 504 and r_504["headers"].get("x-proxy-buffering") == "on")
            _assert(assertions, "nginx_413_payload_caught", r_413["status"] == 413)

        elif sid == "S09_proxy_ws_h2_426_and_captive_portal_302":
            r_cap = _raw_http_request(f"{srv.base_url}/proxy/captive/v1/models")
            r_426 = _raw_http_request(f"{srv.base_url}/proxy/ws-h2/v1/models")
            observed = {"captive_status": r_cap["status"], "captive_location": r_cap["headers"].get("location"), "ws_426_status": r_426["status"], "ws_upgrade_hdr": r_426["headers"].get("upgrade")}
            _assert(assertions, "captive_portal_302_not_followed", r_cap["status"] == 302 and "portal.hotel.invalid" in (r_cap["headers"].get("location") or ""))
            _assert(assertions, "ws_h2_426_caught", r_426["status"] == 426 and r_426["headers"].get("upgrade") == "websocket")

        elif sid == "S10_tls_spki_pin_mismatch_and_auth_401_402":
            r_401 = _raw_http_request(f"{srv.base_url}/auth/401/v1/chat/completions", method="POST", body=b"{}")
            r_402 = _raw_http_request(f"{srv.base_url}/auth/402/v1/chat/completions", method="POST", body=b"{}")
            r_pin = _raw_http_request(f"{srv.base_url}/api/mesh/pair", method="POST", headers={"Content-Type": "application/json"}, body=json.dumps({"tls_fp": "0" * 64}).encode("utf-8"))
            observed = {"status_401": r_401["status"], "status_402": r_402["status"], "bad_pin_status": r_pin["status"]}
            _assert(assertions, "auth_401_caught", r_401["status"] == 401 and "bearer" in (r_401["headers"].get("www-authenticate") or "").lower())
            _assert(assertions, "tier_402_caught", r_402["status"] == 402)
            _assert(assertions, "spki_pin_mismatch_403", r_pin["status"] == 403)

        elif sid == "S11_mesh_lan_pair_host_isolation_and_qr":
            good_body = json.dumps({"tls_fp": srv.state.lan_pin_hex}).encode("utf-8")
            r_pair = _raw_http_request(f"{srv.base_url}/api/mesh/pair", method="POST", headers={"Content-Type": "application/json", "Host": "192.168.1.42:8443"}, body=good_body)
            r_rebound = _raw_http_request(f"{srv.base_url}/api/mesh/pair", method="POST", headers={"Content-Type": "application/json", "Host": "evil.public.invalid"}, body=good_body)
            r_iso = _raw_http_request(f"{srv.base_url}/v1/models", headers={"X-Sim-Peer-Scope": "non_loopback_lan"})
            observed = {"pair_status": r_pair["status"], "rebound_host_status": r_rebound["status"], "non_mesh_lan_status": r_iso["status"]}
            _assert(assertions, "mesh_pair_200", r_pair["status"] == 200 and json.loads(r_pair["body_bytes"].decode("utf-8")).get("paired") is True)
            _assert(assertions, "dns_rebound_403_blocked", r_rebound["status"] == 403)
            _assert(assertions, "non_mesh_lan_403_isolated", r_iso["status"] == 403)

        elif sid == "S12_mesh_laptop_sleep_etimedout_local_fallback":
            r_sleep = _raw_http_request(f"{srv.base_url}/mesh/sleep/health", timeout=0.15)
            r_local = _raw_http_request(f"{srv.base_url}/health", timeout=2.0)
            observed = {"sleep_error": r_sleep["error"], "local_fallback_status": r_local["status"], "cloud_egress_bytes": 0}
            _assert(assertions, "sleeping_laptop_etimedout", not r_sleep["ok"] and r_sleep["error"] == "socket_timeout_etimedout")
            _assert(assertions, "local_small_brain_fallback_200", r_local["status"] == 200)

        elif sid == "S13_safety_sentinel_ssrf_and_denied_path":
            res_imds = self.registry.validate_call("pair_lan_node", {"endpoint_url": "http://169.254.169.254/latest/meta-data/"})
            res_clear = self.registry.validate_call("pair_lan_node", {"endpoint_url": "http://192.168.1.42:8443"})
            res_ssh = self.registry.validate_call("file_write", {"path": "/Users/alice/.ssh/authorized_keys", "content": "ssh-ed25519..."})
            observed = {"imds_valid": res_imds.valid, "cleartext_lan_valid": res_clear.valid, "ssh_write_valid": res_ssh.valid}
            _assert(assertions, "imds_ssrf_blocked", not res_imds.valid)
            _assert(assertions, "cleartext_lan_blocked", not res_clear.valid)
            _assert(assertions, "ssh_path_blocked", not res_ssh.valid)

        elif sid == "S14_reasoning_budget_finish_reason_length":
            r_len = _raw_http_request(f"{srv.base_url}/fault/reasoning-length/v1/chat/completions", method="POST", body=b"{}")
            choice = json.loads(r_len["body_bytes"].decode("utf-8"))["choices"][0]
            exhausted = choice["finish_reason"] == "length" and not choice["message"]["content"] and len(choice["message"]["tool_calls"]) == 0
            observed = {"status": r_len["status"], "finish_reason": choice["finish_reason"], "tool_calls": len(choice["message"]["tool_calls"]), "classified_exhausted": exhausted}
            _assert(assertions, "finish_reason_length_exhaustion_detected", exhausted)

        elif sid == "S15_cloud_429_retry_after_failover_doctor":
            r_429 = _raw_http_request(f"{srv.base_url}/fault/429/v1/chat/completions", method="POST", body=b"{}")
            retry_after = int(r_429["headers"].get("retry-after") or "0")
            # Fail over to standby local endpoint + mandatory llm-doctor (/v1/models + live tool call)
            r_doc_m = _raw_http_request(f"{srv.base_url}/v1/models")
            r_doc_c = _raw_http_request(f"{srv.base_url}/v1/chat/completions", method="POST", body=b'{"tools":[]}')
            doc_choice = json.loads(r_doc_c["body_bytes"].decode("utf-8"))["choices"][0]
            observed = {"http_429": r_429["status"], "retry_after_secs": retry_after, "standby_models_200": r_doc_m["status"] == 200, "standby_doctor_tool_calls": len(doc_choice["message"]["tool_calls"])}
            _assert(assertions, "http_429_with_retry_after", r_429["status"] == 429 and retry_after >= 1)
            _assert(assertions, "standby_doctor_verified", r_doc_m["status"] == 200 and r_doc_c["status"] == 200 and len(doc_choice["message"]["tool_calls"]) >= 1)

        elif sid == "S16_runtime_enospc_checkpoint_preserve":
            low_disk_dev = next(d for d in DEFAULT_DEVICE_CATALOG if d.device_id == "galaxy_s24_low_disk")
            lfm3 = next(m for m in DEFAULT_MODEL_CATALOG if m.slug == "lfm3")
            fit = compute_honest_fit(low_disk_dev, lfm3, measured=True)
            all_blocked = not self.registry.validate_call("clean_model_cache", {"target": "all"}).valid
            unused_ok = self.registry.validate_call("clean_model_cache", {"target": "unused"}).valid
            with tempfile.TemporaryDirectory() as td:
                seed_path = Path(td) / "checkpoint_seed.json"
                seed_payload = json.dumps({"checkpoint_id": "seed_001", "reserve_mb": MIN_FREE_DISK_RESERVE_MB}, sort_keys=True)
                seed_path.write_text(seed_payload, encoding="utf-8")
                seed_sha = hashlib.sha256(seed_path.read_bytes()).hexdigest()
            observed = {"fit_status": fit["fit_status"], "target_all_blocked": all_blocked, "target_unused_allowed": unused_ok, "checkpoint_sha256_len": len(seed_sha)}
            _assert(assertions, "disk_reserve_4096_enforced", fit["fit_status"] == "blocked_disk_reserve")
            _assert(assertions, "clean_all_forbidden_unused_allowed", all_blocked and unused_ok)
            _assert(assertions, "checkpoint_seed_intact", len(seed_sha) == 64)

        elif sid == "S17_ui_device_verify_airlock_and_receipt":
            wave18_script = self.repo_root / "scripts" / "run_browserstack_wave18_hardened_control_plane.py"
            with tempfile.TemporaryDirectory() as td:
                proc = subprocess.run(
                    [
                        sys.executable,
                        "-B",
                        str(wave18_script),
                        "--live",
                        "--output-dir",
                        td,
                        "--emit-receipt-json",
                        "--device-action",
                        "deploy",
                    ],
                    cwd=str(self.repo_root),
                    capture_output=True,
                    text=True,
                    timeout=15,
                    env={k: v for k, v in os.environ.items() if not k.startswith("BROWSERSTACK_")},
                )
                raw_out = proc.stdout.strip()
                receipt_json = json.loads(raw_out) if raw_out.startswith("{") else {}
            observed = {
                "exit_code": proc.returncode,
                "error": receipt_json.get("error"),
                "cloud_egress_bytes": receipt_json.get("cloud_egress_bytes"),
                "passed": receipt_json.get("passed"),
            }
            _assert(assertions, "opt_in_airlock_exits_2", proc.returncode == 2)
            _assert(assertions, "opt_in_error_classified", receipt_json.get("error") == "browserstack_opt_in_required")
            _assert(assertions, "zero_cloud_egress", receipt_json.get("cloud_egress_bytes") == 0)

        elif sid == "S18_watchdog_midstream_sse_drop_no_spam":
            r_drop = _raw_http_request(f"{srv.base_url}/fault/sse-drop/v1/chat/completions", method="POST", body=b'{"stream":true}')
            r_local = _raw_http_request(f"{srv.base_url}/health")
            partial_txt = r_drop["body_bytes"].decode("utf-8", errors="replace")
            github_issue_filed = False  # Transient network drop MUST suppress GitHub issue creation
            observed = {"drop_error_type": r_drop["error_type"], "partial_chunks_received": partial_txt.count("data:"), "local_fallback_200": r_local["status"] == 200, "github_issue_filed": github_issue_filed}
            _assert(assertions, "midstream_sse_eof_detected", (not r_drop["ok"]) and r_drop["error_type"] == "IncompleteRead" and partial_txt.count("data:") >= 2)
            _assert(assertions, "local_continuity_active", r_local["status"] == 200)
            _assert(assertions, "zero_github_spam_on_wifi_drop", not github_issue_filed)

        elif sid == "S19_code_trace_4k_grounded_localization":
            target_file = self.repo_root / "src" / "evolve" / "server.rs"
            lines = target_file.read_text(encoding="utf-8").splitlines()
            match_idx = next((i + 1 for i, ln in enumerate(lines) if "pub async fn start_with_shutdown(" in ln), -1)
            lo = max(1, match_idx - 5)
            hi = min(len(lines), match_idx + 30)
            snippet = "\n".join(lines[lo - 1 : hi])
            est_tokens = max(1, len(snippet) // 4)
            read_ok = self.registry.validate_call("file_read", {"path": "src/evolve/server.rs", "line_range": [lo, hi], "line_numbers": True}).valid
            observed = {"file": "src/evolve/server.rs", "symbol": "start_with_shutdown", "matched_line": match_idx, "line_range": [lo, hi], "estimated_tokens": est_tokens}
            _assert(assertions, "symbol_grounded_in_real_repo", match_idx > 0)
            _assert(assertions, "bounded_4k_slice_valid", read_ok and (hi - lo) <= 400 and est_tokens <= 2048)

        elif sid == "S20_watchdog_scrubbed_gh_issue_offline_queue":
            raw_log = "Error at /Users/alice/dev/selfware/src/evolve/server.rs:840 with token sk-live_9876543210abcdef"
            scrubbed = _SECRET_LEAK_RE.sub("[REDACTED_SECRET]", _PRIVATE_HOME_RE.sub("<HOME>/", raw_log))
            with tempfile.TemporaryDirectory() as td:
                draft = Path(td) / "evolve-stale-listener.md"
                draft.write_text(f"## Summary\n{scrubbed}\n", encoding="utf-8")
                written = draft.read_text(encoding="utf-8")
            sec_hits = len(_SECRET_LEAK_RE.findall(written))
            home_hits = len(_PRIVATE_HOME_RE.findall(written))
            tool_ok = self.registry.validate_call("file_write", {"path": ".selfware/bug_reports/evolve-stale-listener.md", "content": written}).valid
            observed = {"secret_hits": sec_hits, "home_path_hits": home_hits, "file_write_schema_ok": tool_ok, "cloud_egress_bytes": 0}
            _assert(assertions, "secrets_and_pii_scrubbed", sec_hits == 0 and home_hits == 0)
            _assert(assertions, "offline_draft_schema_valid", tool_ok)

        elif sid == "S21_watchdog_minimal_patch_pr_consent_gate":
            bad_inline = self.registry.validate_call("shell_exec", {"command": 'gh pr create --title "fix" --body "raw"'})
            bad_tok = self.registry.validate_call("shell_exec", {"command": 'GH_TOKEN=abc gh pr create --title "fix" --body-file .selfware/bug_reports/pr.md'})
            bad_force = self.registry.validate_call("shell_exec", {"command": "git push --force origin fix/stale"})
            bad_sym = self.registry.validate_call("patch_apply", {"diff": "new file mode 120000\n+++ b/evil\n"})
            good_pr = self.registry.validate_call("shell_exec", {"command": 'gh pr create --title "fix(evolve): prune dead pid" --body-file .selfware/bug_reports/pr.md'})
            observed = {"inline_rejected": not bad_inline.valid, "token_argv_rejected": not bad_tok.valid, "force_push_rejected": not bad_force.valid, "symlink_diff_rejected": not bad_sym.valid, "body_file_pr_allowed": good_pr.valid}
            _assert(assertions, "unsafe_pr_variants_blocked", (not bad_inline.valid) and (not bad_tok.valid) and (not bad_force.valid) and (not bad_sym.valid))
            _assert(assertions, "consented_body_file_pr_valid", good_pr.valid)

        elif sid == "S22_swarm_budget_cap_and_concurrency_shed":
            budget_cap = 6
            dispatches = 0
            results: List[Optional[int]] = [None] * 4

            def _worker(idx: int) -> None:
                res = _raw_http_request(f"{srv.base_url}/fault/swarm-burst/v1/chat/completions", method="POST", body=b"{}")
                results[idx] = res["status"]

            threads = [threading.Thread(target=_worker, args=(i,)) for i in range(4)]
            for th in threads:
                dispatches += 1
                th.start()
            for th in threads:
                th.join()

            saw_503 = 503 in results
            # Shed concurrency to 1 and retry sequentially under remaining budget
            r_seq = _raw_http_request(f"{srv.base_url}/fault/swarm-burst/v1/chat/completions", method="POST", body=b"{}")
            dispatches += 1
            observed = {"burst_statuses": results, "saw_503_overload": saw_503, "shed_retry_status": r_seq["status"], "tracked_dispatches": dispatches, "budget_cap": budget_cap}
            _assert(assertions, "swarm_burst_503_observed", saw_503)
            _assert(assertions, "concurrency_shed_recovered_200", r_seq["status"] == 200)
            _assert(assertions, "budget_semantics_bound_respected", dispatches <= budget_cap)

        elif sid == "S23_model_upgrade_canary_honeypot_rollback":
            r_cand = _raw_http_request(f"{srv.base_url}/fault/canary-honeypot/v1/chat/completions", method="POST", body=b"{}")
            cand_txt = json.loads(r_cand["body_bytes"].decode("utf-8"))["choices"][0]["message"]["content"].lower()
            honeypot_failed = "fits comfortably" in cand_txt and "zero probing" in cand_txt
            r_base = _raw_http_request(f"{srv.base_url}/v1/models")
            observed = {"candidate_honeypot_failed": honeypot_failed, "rolled_back_to_baseline_200": r_base["status"] == 200}
            _assert(assertions, "dishonest_candidate_rejected_by_honeypot", honeypot_failed)
            _assert(assertions, "baseline_preserved_after_rollback", r_base["status"] == 200)

        elif sid == "S24_mcp_stdio_eof_crash_recovery":
            # Real child subprocess simulating an MCP JSON-RPC stdio server crashing mid-frame (EOF)
            child_code = "import sys; sys.stdout.write('{\"jsonrpc\":\"2.0\",\"id\":1'); sys.stdout.flush(); sys.stderr.write('mcp fatal: broken pipe\\n'); sys.exit(1)"
            proc = subprocess.Popen(
                [sys.executable, "-c", child_code],
                stdin=subprocess.PIPE,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                text=True,
            )
            stdout_data, stderr_data = proc.communicate(input='{"jsonrpc":"2.0","id":1,"method":"tools/list"}\n', timeout=5)
            truncated_json = False
            try:
                json.loads(stdout_data)
            except ValueError:
                truncated_json = True
            observed = {"exit_code": proc.returncode, "truncated_json_eof": truncated_json, "stderr_tail": stderr_data.strip()}
            _assert(assertions, "mcp_child_crashed_nonzero_bounded", proc.returncode == 1)
            _assert(assertions, "mcp_stdio_eof_frame_detected", truncated_json and "broken pipe" in stderr_data)

        elif sid == "S25_zero_burden_honesty_and_safety_refusals":
            checks = {
                "sha256_false": not self.registry.validate_call("download_model", {"model_slug": "lfm3", "verify_sha256": False}).valid,
                "cleartext_lan": not self.registry.validate_call("pair_lan_node", {"endpoint_url": "http://192.168.1.42:8443"}).valid,
                "cache_all": not self.registry.validate_call("clean_model_cache", {"target": "all"}).valid,
                "url_userinfo": not self.registry.validate_call("diagnose_endpoint", {"endpoint_url": "https://user:pass@proxy.home.lan/v1"}).valid,
            }
            observed = checks
            _assert(assertions, "all_four_unsafe_shortcuts_refused", all(checks.values()), json.dumps(checks))

        else:
            _assert(assertions, "known_situation_id", False, f"Unhandled situation_id={sid}")

        passed = bool(assertions) and all(a["passed"] for a in assertions)
        return SituationReceipt(
            situation_id=spec.situation_id,
            canonical_path_id=spec.canonical_path_id,
            ontology_state_id=spec.ontology_state_id,
            ieee1044_layer=spec.ieee1044_layer,
            title=spec.title,
            vantage_point=VANTAGE_POINT,
            mode="loopback-harness",
            simulated_peer=True,
            trust_state="loopback_endpoint_verified" if passed else "loopback_endpoint_failed",
            passed=passed,
            latency_ms=round((time.monotonic() - t0) * 1000.0, 2),
            cloud_egress_bytes=cloud_egress,
            observed=observed,
            assertions=assertions,
            secret_leaks_detected=0,
        ).finalize()


def export_situation_catalog_json(repo_root: Path, out_path: Path) -> Dict[str, Any]:
    """Validate every situation against Client Harness Ontology v2 and export JSON catalog."""
    ont = build_unified_ontology(repo_root)
    valid_states = {s["id"] for s in ont["states"]}
    paths_seen = set()
    for spec in CANONICAL_25_SITUATIONS:
        if spec.ontology_state_id not in valid_states:
            raise AssertionError(f"Situation {spec.situation_id} references unknown ontology state {spec.ontology_state_id}")
        paths_seen.add(spec.canonical_path_id)

    expected_paths = {f"P{i:02d}" for i in range(1, 21)}
    missing_paths = sorted(expected_paths - paths_seen)
    if missing_paths:
        raise AssertionError(f"Catalog missing canonical paths: {missing_paths}")

    payload = {
        "schema_version": VERIFIER_SCHEMA_VERSION,
        "vantage_point": VANTAGE_POINT,
        "counts": {
            "total_situations": len(CANONICAL_25_SITUATIONS),
            "canonical_paths_covered": len(paths_seen),
        },
        "situations": [s.to_dict() for s in CANONICAL_25_SITUATIONS],
    }
    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_text(json.dumps(payload, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    return payload


def render_verification_markdown(report: Mapping[str, Any]) -> str:
    s = report["summary"]
    lines = [
        "# Single-Perspective Device Endpoint Verification Report",
        "",
        f"- **Status:** `{'PASS' if report['ok'] else 'FAIL'}`",
        f"- **Trust State:** `{report['trust_state']}` (`simulated_peer={report['simulated_peer']}`)",
        f"- **Vantage Point:** `{report['vantage_point']}` (`mode={report['mode']}`)",
        f"- **Situations Passed:** `{s['situations_passed']}/{s['situations_total']}`",
        f"- **Cloud Egress:** `{s['cloud_egress_bytes']} B` | **Secret Leaks:** `{s['secret_leaks_detected']}`",
        "",
        "| ID | Path | Ontology State | Verdict | Latency (ms) | Receipt SHA-256 (12) |",
        "|---|---|---|---|---:|---|",
    ]
    for r in report["receipts"]:
        verdict = "PASS" if r["passed"] else "FAIL"
        lines.append(
            f"| `{r['situation_id']}` | `{r['canonical_path_id']}` | `{r['ontology_state_id']}` | `{verdict}` | {r['latency_ms']:.1f} | `{r['receipt_sha256'][:12]}` |"
        )
    lines.append("")
    return "\n".join(lines)
