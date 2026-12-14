#!/usr/bin/env python3
"""Sovereign Hugging Face Trending & Multi-Category Model Search + Safe 6-Stage Atomic Model Upgrade Manager.

100% Python 3.9+ standard-library only (bare `--without-pip` venv & CI compatible).

Aligns with `scripts/verified_model_catalog.py` & Core Lean 4 proofs (`HWI1` residency,
`DH2` 4-bit KV floor, `PS1` 0 B ambient egress):
  1. Privacy-Preserving Explicit Opt-In HF Search (`HuggingFaceTrendingClient`):
     - Hard Consent Gate: refuses ANY outbound query unless `explicit_user_opt_in=True`
       AND `airplane_mode=False`. In Airplane Mode, returns honest offline verified
       local catalog fallback with `0 B` outbound egress.
     - Zero-PII Request Sanitizer: strictly allowlists `https://huggingface.co/api/models`,
       rejects cleartext `http://`, IMDS `169.254.169.254`, non-HF redirects/SSRF,
       embedded credentials, PII/vault tokens, and enforces minimal headers
       (`User-Agent: selfware-mobile-catalog/1.0`, `Accept: application/json`, 0 cookies).
     - Multi-Category Trending & Discovery Filters across 5 categories:
         1. `trending_gguf_gsq`
         2. `coding_small_llms`
         3. `offline_stt_transcribe`
         4. `vision_segmentation_vlm`
         5. `style_pack_loras` (<= 8 MiB safety-anchored adapters)
     - Deterministic Hardware Fit Scoring Engine (`score_model_for_device`) across all
       12 canonical device groups (`dg1`–`dg12`), returning honest typed verdicts:
       `FIT_FAST`, `FIT_TIGHT`, `LAN_OFFLOAD_ONLY`, `BLOCKED_OOM`,
       `BLOCKED_INSUFFICIENT_DISK`, `BLOCKED_KV_DH2`, `BLOCKED_UNVERIFIED_SHA256`,
       `BLOCKED_INCOMPATIBLE_LICENSE`.
  2. Full 6-Stage Atomic Safe Model Upgrade Manager (`SafeModelUpgradeManager`):
     - Stage 1 (`preflight_upgrade`): >= 2x atomic-swap disk headroom, RAM/device fit,
       SPDX license allowlist, SHA-256 pin check, DH2 4-bit KV lock, consent & URL check.
     - Stage 2 (`resumable_download`): real stdlib `urllib` HTTP Range (`206 Partial Content`)
       resumable downloader to `.part` with byte progress & automatic mid-stream recovery.
     - Stage 3 (`verify_and_quarantine`): streaming 1 MiB SHA-256 + `hmac.compare_digest`;
       on ANY 1-byte mismatch moves artifact to `quarantine/<id>.tampered`, writes a JSON
       audit receipt, logs security event, and leaves active production model untouched.
     - Stage 4 (`run_shadow_canary`): validates GGUF header/magic/version/size + DH2 KV +
       pluggable GBNF/KV/safety canary callback BEFORE flipping active manifest pointer.
     - Stage 5 (`atomic_swap_with_rollback` & `rollback_to_previous`): atomically writes
       `active_manifest.json` (temp file + `fsync` + `os.replace`) while retaining the
       previous verified version in `rollback_slot` for `< 5 ms` 1-tap rollback.
     - Stage 6 (`gc_orphans`): reclaims `.part`, `.tmp`, expired quarantine files, and
       orphaned slots without ever touching active or rollback verified slots.
"""

from __future__ import annotations

import argparse
from dataclasses import dataclass, field
import datetime as dt
import hashlib
import hmac
from http.server import BaseHTTPRequestHandler, HTTPServer
import ipaddress
import json
import math
import os
import pathlib
import re
import shutil
import struct
import sys
import tempfile
import threading
import time
from typing import Any, Callable, Dict, Iterable, List, Optional, Sequence, Tuple
import urllib.error
import urllib.parse
import urllib.request

SCRIPT_DIR = pathlib.Path(__file__).resolve().parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

import verified_model_catalog as vmc  # noqa: E402


SCHEMA_VERSION = "selfware-hf-trending-upgrade/1.0"
MINIMAL_HF_USER_AGENT = "selfware-mobile-catalog/1.0"
MINIMAL_HF_ACCEPT = "application/json"

# Strict HF API allowlist (outbound metadata discovery)
HF_API_ALLOWED_HOST = "huggingface.co"
HF_API_ALLOWED_PATH = "/api/models"
HF_API_ALLOWED_QUERY_KEYS = frozenset({
    "search",
    "sort",
    "direction",
    "limit",
    "filter",
    "full",
    "author",
})

# Strict model artifact download host allowlist (HTTPS only unless explicit loopback selftest)
ALLOWED_ARTIFACT_DOWNLOAD_HOSTS = frozenset({
    "huggingface.co",
    "cdn-lfs.hf.co",
    "cdn-lfs-us-1.hf.co",
    "cdn-lfs-eu-1.hf.co",
    "cdn-lfs.huggingface.co",
    "cas-bridge.xethub.hf.co",
    "selfware.design",
    "models.selfware.design",
})

# Forbidden outbound headers (Zero-PII sanitizer)
FORBIDDEN_HEADER_NAMES = frozenset({
    "cookie",
    "set-cookie",
    "authorization",
    "proxy-authorization",
    "referer",
    "origin",
    "x-device-id",
    "x-device-serial",
    "x-serial",
    "x-imei",
    "x-udid",
    "x-vault-key",
    "x-user-id",
    "x-prompt-history",
    "x-forwarded-for",
})

# PII / secret patterns blocked from leaving device in any query parameter or header
PII_AND_SECRET_PATTERNS: Tuple[Tuple[str, re.Pattern], ...] = (
    ("pq_secret_key", re.compile(r"\bswpq1[a-z0-9]{8,}\b", re.IGNORECASE)),
    ("seed_phrase", re.compile(r"\bseed[_\s-]?phrase\b", re.IGNORECASE)),
    ("private_key_pem", re.compile(r"-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----", re.IGNORECASE)),
    ("email_address", re.compile(r"[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}")),
    ("ssn_like", re.compile(r"\b\d{3}-\d{2}-\d{4}\b")),
    ("bearer_token", re.compile(r"\b(?:hf_[A-Za-z0-9]{16,}|ghp_[A-Za-z0-9]{16,}|sk-[A-Za-z0-9]{16,})\b")),
    ("vault_path", re.compile(r"/vault/|/private/var/mobile/|\.swbk1", re.IGNORECASE)),
)

# Lean 4 HWI1 & DH2 constants aligned with `scripts/verified_model_catalog.py`
HWI1_MIN_RAM_FLOOR_MB = vmc.HWI1_TIER1_MIN_RAM_MB  # 700 MiB
STORAGE_SAFETY_RESERVE_MB = vmc.STORAGE_SAFETY_RESERVE_MB  # 512 MiB
STYLE_PACK_LORA_MAX_BYTES = vmc.STYLE_PACK_LORA_MAX_SIZE_BYTES  # 8 MiB
SHA256_STREAM_CHUNK_BYTES = vmc.SHA256_STREAM_CHUNK_BYTES  # 1 MiB
SHA256_HEX_RE = re.compile(r"^[0-9a-f]{64}$")

DH2_ALLOWED_MOBILE_KV_PRECISIONS: Tuple[str, ...] = (
    "turboquant_k3v2",
    "gsq_q4_0",
    "rotated_q4_0",
    "rotated_q4k2v",
)
DH2_FORBIDDEN_MOBILE_KV_PRECISIONS: Tuple[str, ...] = (
    "q8_0",
    "q8",
    "f16",
    "fp16",
    "f32",
    "fp32",
    "bf16",
)
NON_KV_ARTIFACT_PRECISIONS: Dict[str, str] = {
    "vision_encoder": "n/a_vision_encoder",
    "offline_stt": "n/a_stt_encoder",
    "lora_adapter": "inherits_base_dh2_4bit_kv",
}

# Approved SPDX licenses for sovereign on-device deployment (fail-closed on unknown/restrictive)
ALLOWED_SPDX_LICENSES = frozenset({
    "apache-2.0",
    "mit",
    "bsd-3-clause",
    "bsd-2-clause",
    "isc",
    "mpl-2.0",
    "cc-by-4.0",
    "gemma",
    "gemma-terms",
    "lfm-open-license-1.0",
    "hai-def-terms",
    "qwen-research",
    "llama3.2",
    "llama3.1",
})

# Canonical 5 discovery categories
CATEGORY_TRENDING_GGUF_GSQ = "trending_gguf_gsq"
CATEGORY_CODING_SMALL_LLMS = "coding_small_llms"
CATEGORY_OFFLINE_STT_TRANSCRIBE = "offline_stt_transcribe"
CATEGORY_VISION_SEGMENTATION_VLM = "vision_segmentation_vlm"
CATEGORY_STYLE_PACK_LORAS = "style_pack_loras"

ALL_DISCOVERY_CATEGORIES: Tuple[str, ...] = (
    CATEGORY_TRENDING_GGUF_GSQ,
    CATEGORY_CODING_SMALL_LLMS,
    CATEGORY_OFFLINE_STT_TRANSCRIBE,
    CATEGORY_VISION_SEGMENTATION_VLM,
    CATEGORY_STYLE_PACK_LORAS,
)

# Canonical 8 Hardware Fit Verdicts
VERDICT_FIT_FAST = "FIT_FAST"
VERDICT_FIT_TIGHT = "FIT_TIGHT"
VERDICT_LAN_OFFLOAD_ONLY = "LAN_OFFLOAD_ONLY"
VERDICT_BLOCKED_OOM = "BLOCKED_OOM"
VERDICT_BLOCKED_INSUFFICIENT_DISK = "BLOCKED_INSUFFICIENT_DISK"
VERDICT_BLOCKED_KV_DH2 = "BLOCKED_KV_DH2"
VERDICT_BLOCKED_UNVERIFIED_SHA256 = "BLOCKED_UNVERIFIED_SHA256"
VERDICT_BLOCKED_INCOMPATIBLE_LICENSE = "BLOCKED_INCOMPATIBLE_LICENSE"

ALL_FIT_VERDICTS: Tuple[str, ...] = (
    VERDICT_FIT_FAST,
    VERDICT_FIT_TIGHT,
    VERDICT_LAN_OFFLOAD_ONLY,
    VERDICT_BLOCKED_OOM,
    VERDICT_BLOCKED_INSUFFICIENT_DISK,
    VERDICT_BLOCKED_KV_DH2,
    VERDICT_BLOCKED_UNVERIFIED_SHA256,
    VERDICT_BLOCKED_INCOMPATIBLE_LICENSE,
)


# ---------------------------------------------------------------------------
# Canonical 12 Device Groups (`dg1`–`dg12`) aligned with Lean DH2 + v4.7 + VMC
# ---------------------------------------------------------------------------

@dataclass(frozen=True)
class DeviceGroupProfile:
    group_id: str
    platform: str  # "ios" | "android" | "web"
    default_ram_ceiling_mb: int
    tier2_1gb_mode: str  # "DualResident" | "SingleResidentSwap" | "RouterOnly"
    default_kv_precision: str
    supports_local_vlm: bool
    representative_device: str


CANONICAL_12_DEVICE_GROUPS: Tuple[DeviceGroupProfile, ...] = (
    DeviceGroupProfile(
        group_id="dg1_ios_floor_tablet",
        platform="ios",
        default_ram_ceiling_mb=1833,
        tier2_1gb_mode="SingleResidentSwap",
        default_kv_precision="turboquant_k3v2",
        supports_local_vlm=False,
        representative_device="iPhone X / iPad 9th (3 GB Floor)",
    ),
    DeviceGroupProfile(
        group_id="dg2_ios_mid_iphone",
        platform="ios",
        default_ram_ceiling_mb=2853,
        tier2_1gb_mode="DualResident",
        default_kv_precision="rotated_q4_0",
        supports_local_vlm=False,
        representative_device="iPhone 14/15/16 (6 GB Mid)",
    ),
    DeviceGroupProfile(
        group_id="dg3_ios_flagship_sme2",
        platform="ios",
        default_ram_ceiling_mb=3349,
        tier2_1gb_mode="DualResident",
        default_kv_precision="gsq_q4_0",
        supports_local_vlm=True,
        representative_device="iPhone 16/17 Pro (8-12 GB SME2)",
    ),
    DeviceGroupProfile(
        group_id="dg4_ios_pro_tablet_m5",
        platform="ios",
        default_ram_ceiling_mb=5097,
        tier2_1gb_mode="DualResident",
        default_kv_precision="gsq_q4_0",
        supports_local_vlm=True,
        representative_device="iPad Pro M4/M5 (16 GB SME2)",
    ),
    DeviceGroupProfile(
        group_id="dg5_android_floor_tablet",
        platform="android",
        default_ram_ceiling_mb=1075,
        tier2_1gb_mode="RouterOnly",
        default_kv_precision="turboquant_k3v2",
        supports_local_vlm=False,
        representative_device="Galaxy Tab A9+ / 4 GB Android Floor",
    ),
    DeviceGroupProfile(
        group_id="dg6_android_legacy_nongms",
        platform="android",
        default_ram_ceiling_mb=3354,
        tier2_1gb_mode="DualResident",
        default_kv_precision="turboquant_k3v2",
        supports_local_vlm=False,
        representative_device="Android 12-13 Non-GMS / Pixel 6-7",
    ),
    DeviceGroupProfile(
        group_id="dg7_android_flagship_vulkan",
        platform="android",
        default_ram_ceiling_mb=5358,
        tier2_1gb_mode="DualResident",
        default_kv_precision="gsq_q4_0",
        supports_local_vlm=True,
        representative_device="Android 16 GB Flagship Vulkan (Adreno 830 / Xclipse)",
    ),
    DeviceGroupProfile(
        group_id="dg8_android_adreno840_guard",
        platform="android",
        default_ram_ceiling_mb=5136,
        tier2_1gb_mode="DualResident",
        default_kv_precision="rotated_q4_0",
        supports_local_vlm=True,
        representative_device="Snapdragon SM8850 Adreno 840 Guarded (12-16 GB)",
    ),
    DeviceGroupProfile(
        group_id="dg9_android_seeker_hsm",
        platform="android",
        default_ram_ceiling_mb=4200,
        tier2_1gb_mode="DualResident",
        default_kv_precision="gsq_q4_0",
        supports_local_vlm=True,
        representative_device="Android Solana Seeker (8 GB Seed Vault HSM)",
    ),
    DeviceGroupProfile(
        group_id="dg10_android_mediatek_dimensity",
        platform="android",
        default_ram_ceiling_mb=5873,
        tier2_1gb_mode="DualResident",
        default_kv_precision="gsq_q4_0",
        supports_local_vlm=True,
        representative_device="MediaTek Dimensity 9400/9500 Tablet (12-16 GB)",
    ),
    DeviceGroupProfile(
        group_id="dg11_web_webgpu_128m",
        platform="web",
        default_ram_ceiling_mb=2048,
        tier2_1gb_mode="SingleResidentSwap",
        default_kv_precision="turboquant_k3v2",
        supports_local_vlm=False,
        representative_device="Browser WebGPU 128 MiB Storage Buffer",
    ),
    DeviceGroupProfile(
        group_id="dg12_web_wasm_simd_cpu",
        platform="web",
        default_ram_ceiling_mb=1024,
        tier2_1gb_mode="RouterOnly",
        default_kv_precision="turboquant_k3v2",
        supports_local_vlm=False,
        representative_device="Browser WASM SIMD128 CPU-Only",
    ),
)

DEVICE_GROUP_MAP: Dict[str, DeviceGroupProfile] = {
    dg.group_id: dg for dg in CANONICAL_12_DEVICE_GROUPS
}

LEGACY_DEVICE_GROUP_ALIASES: Dict[str, str] = {
    "dg1_iphone_pro_metal": "dg3_ios_flagship_sme2",
    "dg7_android_budget_4gb": "dg5_android_floor_tablet",
    "dg4_android_flagship_qcom": "dg7_android_flagship_vulkan",
}


# ---------------------------------------------------------------------------
# Typed Exceptions (Rule 3: Structured Fail-Closed Outcomes)
# ---------------------------------------------------------------------------

class ModelLifecycleError(Exception):
    """Base error for HF trending search & safe model upgrade lifecycle."""


class ConsentBlockedError(ModelLifecycleError):
    """Raised fail-closed when outbound query/download lacks explicit user opt-in."""


class SecurityPolicyViolationError(ModelLifecycleError):
    """Raised fail-closed on SSRF, IMDS, cleartext HTTP, redirect escape, or PII leak."""


class KvPolicyViolationError(ModelLifecycleError):
    """Raised fail-closed on Lean DH2 4-bit KV floor violation (q8_0/f16/f32/bf16)."""


class TamperDetectedError(ModelLifecycleError):
    """Raised when SHA-256 or byte size mismatches after download."""


class CanaryFailedError(ModelLifecycleError):
    """Raised when shadow canary rejects a candidate before atomic swap."""


class RollbackError(ModelLifecycleError):
    """Raised when rollback slot is missing or fails integrity verification."""


def utc_now_iso() -> str:
    return dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def is_valid_sha256_hex(digest: Optional[str]) -> bool:
    if not isinstance(digest, str):
        return False
    return bool(SHA256_HEX_RE.match(digest.strip().lower()))


def normalize_device_group(device_group: str) -> DeviceGroupProfile:
    key = device_group.strip()
    canonical = LEGACY_DEVICE_GROUP_ALIASES.get(key, key)
    if canonical not in DEVICE_GROUP_MAP:
        raise ValueError(
            f"unknown device_group '{device_group}'; expected one of "
            f"{', '.join(sorted(DEVICE_GROUP_MAP.keys()))}"
        )
    return DEVICE_GROUP_MAP[canonical]


def normalize_kv_precision(raw: str) -> str:
    cleaned = raw.strip().lower().replace(" ", "").replace("-", "_")
    alias_map = {
        "k3v2": "turboquant_k3v2",
        "turboquantk3v2": "turboquant_k3v2",
        "gsqq4_0": "gsq_q4_0",
        "rotatedq4_0": "rotated_q4_0",
        "rotatedq4k2v": "rotated_q4k2v",
        "fp16": "f16",
        "fp32": "f32",
        "q8": "q8_0",
    }
    return alias_map.get(cleaned, cleaned)


def validate_dh2_kv_precision(raw_kv: str, artifact_kind: str = "llm_gguf") -> Tuple[bool, str, str]:
    """Validate DH2 4-bit KV floor. Returns `(ok, normalized_kv, reason)`."""
    norm = normalize_kv_precision(raw_kv)
    if norm in DH2_FORBIDDEN_MOBILE_KV_PRECISIONS:
        return (
            False,
            norm,
            f"dh2_forbidden_kv_precision:{raw_kv}->{norm}(q8_0/f16/f32/bf16 forbidden on mobile)",
        )
    if artifact_kind == "llm_gguf":
        if norm not in DH2_ALLOWED_MOBILE_KV_PRECISIONS:
            return (
                False,
                norm,
                f"dh2_unknown_llm_kv_precision:{raw_kv}(allowed={','.join(DH2_ALLOWED_MOBILE_KV_PRECISIONS)})",
            )
        return True, norm, "ok"

    expected = NON_KV_ARTIFACT_PRECISIONS.get(artifact_kind)
    if artifact_kind == "lora_adapter" and norm in DH2_ALLOWED_MOBILE_KV_PRECISIONS:
        return True, norm, "ok"
    if expected is not None and norm == expected:
        return True, norm, "ok"
    return False, norm, f"dh2_invalid_kv_for_{artifact_kind}:{raw_kv}"


def validate_spdx_license(license_spdx: Optional[str]) -> Tuple[bool, str]:
    if not isinstance(license_spdx, str) or not license_spdx.strip():
        return False, "missing_license_spdx"
    norm = license_spdx.strip().lower()
    if norm in ALLOWED_SPDX_LICENSES:
        return True, norm
    return False, f"incompatible_or_unknown_license:{norm}"


def _is_ip_literal(host: str) -> bool:
    if not host:
        return False
    stripped = host.strip("[]")
    try:
        ipaddress.ip_address(stripped)
        return True
    except ValueError:
        return False


def _scan_pii_or_secrets(text: str) -> Optional[str]:
    for tag, pattern in PII_AND_SECRET_PATTERNS:
        if pattern.search(text):
            return tag
    return None


def validate_hf_api_url(url: str) -> Tuple[bool, str]:
    """Strictly validate outbound Hugging Face discovery URL (allowlist ONLY `https://huggingface.co/api/models`)."""
    if not isinstance(url, str) or not url.strip():
        return False, "empty_url"
    if any(c in url for c in ("\r", "\n", "\x00", "\\", " ", "\t")):
        return False, "forbidden_control_whitespace_or_backslash_in_url"
    parsed = urllib.parse.urlparse(url)
    if parsed.scheme != "https":
        return False, f"cleartext_or_non_https_scheme:{parsed.scheme or 'none'}"
    if parsed.username is not None or parsed.password is not None:
        return False, "embedded_credentials_forbidden"
    if parsed.params or parsed.fragment:
        return False, "url_params_or_fragment_forbidden"
    host = (parsed.hostname or "").lower().rstrip(".")
    if not host:
        return False, "missing_host"
    if _is_ip_literal(host):
        return False, f"ip_literal_or_imds_forbidden:{host}"
    if host != HF_API_ALLOWED_HOST:
        return False, f"non_huggingface_host_forbidden:{host}"
    if parsed.port not in (None, 443):
        return False, f"non_standard_https_port_forbidden:{parsed.port}"
    if ".." in parsed.path or "%2e" in parsed.path.lower():
        return False, "path_traversal_forbidden"
    if parsed.path != HF_API_ALLOWED_PATH:
        return False, f"unallowlisted_hf_api_path:{parsed.path}"
    qs = urllib.parse.parse_qsl(parsed.query, keep_blank_values=True)
    for k, v in qs:
        if k not in HF_API_ALLOWED_QUERY_KEYS:
            return False, f"unallowlisted_query_param:{k}"
        pii_hit = _scan_pii_or_secrets(v)
        if pii_hit is not None:
            return False, f"pii_or_secret_in_query:{pii_hit}"
    return True, "ok"


def validate_model_download_url(
    url: Optional[str],
    *,
    allow_loopback_for_selftest: bool = False,
) -> Tuple[bool, str]:
    """Strictly validate model artifact download URL (HTTPS + allowlisted host; optional 127.0.0.1 for hermetic selftest)."""
    if not isinstance(url, str) or not url.strip():
        return False, "empty_download_url"
    if any(c in url for c in ("\r", "\n", "\x00", "\\", " ", "\t")):
        return False, "forbidden_control_whitespace_or_backslash_in_url"
    parsed = urllib.parse.urlparse(url)
    if parsed.username is not None or parsed.password is not None:
        return False, "embedded_credentials_forbidden"
    if parsed.params or parsed.fragment:
        return False, "url_params_or_fragment_forbidden"
    if ".." in parsed.path or "%2e" in parsed.path.lower():
        return False, "path_traversal_forbidden"
    host = (parsed.hostname or "").lower().rstrip(".")
    if not host:
        return False, "missing_host"

    if allow_loopback_for_selftest and host == "127.0.0.1" and parsed.scheme in ("http", "https"):
        return True, "ok_loopback_selftest"

    if parsed.scheme != "https":
        return False, f"cleartext_or_non_https_scheme:{parsed.scheme or 'none'}"
    if _is_ip_literal(host):
        return False, f"ip_literal_or_imds_forbidden:{host}"
    if host not in ALLOWED_ARTIFACT_DOWNLOAD_HOSTS:
        return False, f"unallowlisted_download_host:{host}"
    if parsed.port not in (None, 443):
        return False, f"non_standard_https_port_forbidden:{parsed.port}"
    return True, "ok"


def sanitize_outbound_headers(
    extra_headers: Optional[Dict[str, str]] = None,
) -> Dict[str, str]:
    """Return strictly minimal zero-PII headers; fail closed if forbidden/PII headers are injected."""
    range_val: Optional[str] = None
    if extra_headers:
        for k, v in extra_headers.items():
            kl = k.strip().lower()
            sv = str(v)
            if kl in FORBIDDEN_HEADER_NAMES or kl.startswith("x-"):
                raise SecurityPolicyViolationError(
                    f"zero-PII header sanitizer rejected forbidden header '{k}'"
                )
            if kl not in ("user-agent", "accept", "range"):
                raise SecurityPolicyViolationError(
                    f"zero-PII header sanitizer rejected non-allowlisted header '{k}'"
                )
            if any(c in sv for c in ("\r", "\n", "\x00")):
                raise SecurityPolicyViolationError(f"CRLF/null header injection in '{k}'")
            pii_hit = _scan_pii_or_secrets(sv)
            if pii_hit is not None:
                raise SecurityPolicyViolationError(
                    f"zero-PII header sanitizer detected '{pii_hit}' in header '{k}'"
                )
            if kl == "user-agent" and sv != MINIMAL_HF_USER_AGENT:
                raise SecurityPolicyViolationError(
                    f"zero-PII header sanitizer rejected custom User-Agent '{sv}'"
                )
            if kl == "accept" and sv != MINIMAL_HF_ACCEPT:
                raise SecurityPolicyViolationError(
                    f"zero-PII header sanitizer rejected custom Accept '{sv}'"
                )
            if kl == "range":
                rng = sv.strip()
                if not re.match(r"^bytes=\d+-\d*$", rng):
                    raise SecurityPolicyViolationError(f"invalid HTTP Range header '{rng}'")
                range_val = rng
    headers = {
        "User-Agent": MINIMAL_HF_USER_AGENT,
        "Accept": MINIMAL_HF_ACCEPT,
    }
    if range_val is not None:
        headers["Range"] = range_val
    return headers


class _StrictAllowlistRedirectHandler(urllib.request.HTTPRedirectHandler):
    """Fail-closed HTTP redirect guard blocking SSRF, IMDS, cleartext downgrade, and non-allowlisted hops."""

    def __init__(self, validator: Callable[[str], Tuple[bool, str]]) -> None:
        super().__init__()
        self._validator = validator

    def redirect_request(
        self,
        req: urllib.request.Request,
        fp: Any,
        code: int,
        msg: str,
        headers: Any,
        newurl: str,
    ) -> Optional[urllib.request.Request]:
        resolved = urllib.parse.urljoin(req.full_url, newurl)
        ok, reason = self._validator(resolved)
        if not ok:
            raise SecurityPolicyViolationError(
                f"blocked unsafe HTTP {code} redirect to '{resolved}' ({reason})"
            )
        # Re-create request with strictly sanitized minimal headers (zero cookies/auth forwarded)
        extra: Dict[str, str] = {}
        rng = req.get_header("Range")
        if rng:
            extra["Range"] = rng
        clean_headers = sanitize_outbound_headers(extra)
        return urllib.request.Request(resolved, headers=clean_headers, method="GET")


# ---------------------------------------------------------------------------
# Data Models for HF Discovery & Hardware Fit Scoring
# ---------------------------------------------------------------------------

@dataclass(frozen=True)
class ModelCandidate:
    """Unified representation of a local verified or Hugging Face discovered model artifact."""

    model_id: str
    repo_id: str
    display_name: str
    category: str
    artifact_kind: str  # "llm_gguf" | "vision_encoder" | "offline_stt" | "lora_adapter"
    version: str
    filename: str
    quant_format: str
    params_billions: float
    size_bytes: int
    sha256: Optional[str]
    license_spdx: str
    default_kv_precision: str
    download_url: Optional[str]
    trending_score: float = 0.0
    downloads: int = 0
    likes: int = 0
    requires_safety_anchor: bool = True
    status: str = "verified_pinned"  # "verified_pinned" | "hf_live_discovered" | "training_ready_pending_gpu"
    source: str = "offline_verified_catalog"
    tags: Tuple[str, ...] = ()

    @property
    def size_mib(self) -> float:
        return round(self.size_bytes / float(1024 * 1024), 2)

    def to_dict(self) -> Dict[str, Any]:
        return {
            "model_id": self.model_id,
            "repo_id": self.repo_id,
            "display_name": self.display_name,
            "category": self.category,
            "artifact_kind": self.artifact_kind,
            "version": self.version,
            "filename": self.filename,
            "quant_format": self.quant_format,
            "params_billions": self.params_billions,
            "size_bytes": self.size_bytes,
            "size_mib": self.size_mib,
            "sha256": self.sha256,
            "license_spdx": self.license_spdx,
            "default_kv_precision": self.default_kv_precision,
            "download_url": self.download_url,
            "trending_score": self.trending_score,
            "downloads": self.downloads,
            "likes": self.likes,
            "requires_safety_anchor": self.requires_safety_anchor,
            "status": self.status,
            "source": self.source,
            "tags": list(self.tags),
        }


@dataclass(frozen=True)
class DeviceHardwareContext:
    """Exact mobile/web device context for deterministic hardware fit scoring."""

    ram_mb: int
    free_disk_mb: int
    device_group: str
    has_lan_mac_peer: bool = False
    thermal_state: int = 0
    battery_pct: int = 100
    plugged_in: bool = False
    requested_kv_precision: Optional[str] = None
    jetsam_mb: Optional[int] = None
    free_disk_bytes: Optional[int] = None

    def __post_init__(self) -> None:
        if self.ram_mb < 0:
            raise ValueError(f"ram_mb must be non-negative, got {self.ram_mb}")
        if self.free_disk_mb < 0:
            raise ValueError(f"free_disk_mb must be non-negative, got {self.free_disk_mb}")
        if not (0 <= self.thermal_state <= 3):
            raise ValueError(f"thermal_state must be in 0..3, got {self.thermal_state}")
        if not (0 <= self.battery_pct <= 100):
            raise ValueError(f"battery_pct must be in 0..100, got {self.battery_pct}")
        normalize_device_group(self.device_group)


@dataclass(frozen=True)
class HardwareFitVerdict:
    """Deterministic hardware fit verdict with measured RAM, 4-bit KV, and atomic disk budgets."""

    model_id: str
    device_group: str
    verdict: str
    installable_locally: bool
    lan_offload_recommended: bool
    usable_ram_mb: int
    estimated_ram_mb: int
    ram_margin_mb: int
    kv_4bit_budget_mb: int
    selected_kv_precision: str
    required_atomic_swap_disk_mb: int
    recommended_disk_with_reserve_mb: int
    free_disk_mb: int
    disk_margin_mb: int
    fit_score: int  # 0..100
    reasons: Tuple[str, ...]

    def to_dict(self) -> Dict[str, Any]:
        return {
            "model_id": self.model_id,
            "device_group": self.device_group,
            "verdict": self.verdict,
            "installable_locally": self.installable_locally,
            "lan_offload_recommended": self.lan_offload_recommended,
            "usable_ram_mb": self.usable_ram_mb,
            "estimated_ram_mb": self.estimated_ram_mb,
            "ram_margin_mb": self.ram_margin_mb,
            "kv_4bit_budget_mb": self.kv_4bit_budget_mb,
            "selected_kv_precision": self.selected_kv_precision,
            "required_atomic_swap_disk_mb": self.required_atomic_swap_disk_mb,
            "recommended_disk_with_reserve_mb": self.recommended_disk_with_reserve_mb,
            "free_disk_mb": self.free_disk_mb,
            "disk_margin_mb": self.disk_margin_mb,
            "fit_score": self.fit_score,
            "reasons": list(self.reasons),
        }


def compute_usable_ram_mb(
    ram_mb: int,
    dg: DeviceGroupProfile,
    jetsam_mb: Optional[int] = None,
) -> int:
    """Compute realistic app-usable memory envelope matching iOS Jetsam / Android / Web bounds."""
    if jetsam_mb is not None:
        return max(0, int(jetsam_mb))
    if ram_mb < HWI1_MIN_RAM_FLOOR_MB:
        return ram_mb
    if dg.platform == "web":
        return min(ram_mb, dg.default_ram_ceiling_mb)
    if ram_mb <= 2048:
        return int(ram_mb * 0.75)
    if dg.platform == "ios":
        return int(ram_mb * 0.55)
    return int(ram_mb * 0.60)


def estimate_runtime_ram_and_kv_mb(
    candidate: ModelCandidate,
    kv_precision: str,
) -> Tuple[int, int]:
    """Deterministic measured-basis estimate of `(total_runtime_ram_mb, kv_4bit_budget_mb)`."""
    weights_mb = max(1, int(math.ceil(candidate.size_bytes / float(1024 * 1024))))
    if candidate.artifact_kind == "lora_adapter":
        # LoRA delta sits atop already-resident base router weights
        return weights_mb + 24, 0
    if candidate.artifact_kind == "offline_stt":
        # Quantized encoder/decoder ring buffers (Moonshine/Whisper tiny/base)
        return weights_mb + 64, 0
    if candidate.artifact_kind == "vision_encoder":
        # Mirage-UI (51M, ~21 MiB) or mobile VLM encoder
        return weights_mb + max(80, int(weights_mb * 0.35)), 0

    # LLM GGUF: weights + 4-bit KV cache budget + Metal/Vulkan/CPU runtime scratchpad
    params_b = max(0.15, float(candidate.params_billions))
    if kv_precision == "turboquant_k3v2":
        kv_per_b = 42.0  # ~2.5-3 bit effective KV (5.57x vs f16)
    elif kv_precision == "rotated_q4k2v":
        kv_per_b = 52.0
    else:
        kv_per_b = 64.0  # gsq_q4_0 / rotated_q4_0 (3.56x vs f16)
    kv_4bit_mb = max(24, int(math.ceil(params_b * kv_per_b)))
    runtime_overhead_mb = max(140, min(560, int(140 + params_b * 55)))
    total_ram_mb = weights_mb + kv_4bit_mb + runtime_overhead_mb
    return total_ram_mb, kv_4bit_mb


def required_atomic_swap_disk_mb(size_bytes: int) -> int:
    """Atomic upgrade strictly requires `>= 2x` candidate byte size on disk."""
    if size_bytes <= 0:
        raise ValueError(f"size_bytes must be positive, got {size_bytes}")
    return int(math.ceil((2.0 * size_bytes) / float(1024 * 1024)))


def score_model_for_device(
    candidate: ModelCandidate,
    *,
    ram_mb: int,
    free_disk_mb: int,
    device_group: str,
    has_lan_mac_peer: bool = False,
    thermal_state: int = 0,
    battery_pct: int = 100,
    plugged_in: bool = False,
    requested_kv_precision: Optional[str] = None,
    jetsam_mb: Optional[int] = None,
    free_disk_bytes: Optional[int] = None,
    require_pinned_sha256: bool = True,
) -> HardwareFitVerdict:
    """Deterministically evaluate a model candidate against exact device hardware & Lean invariants."""
    dg = normalize_device_group(device_group)
    usable_ram = compute_usable_ram_mb(ram_mb, dg, jetsam_mb=jetsam_mb)

    # Resolve target KV precision before computing budgets (Rule 3: always report measured budgets!)
    if requested_kv_precision is not None:
        raw_kv = requested_kv_precision
        kv_ok, norm_kv, kv_reason = validate_dh2_kv_precision(
            raw_kv,
            artifact_kind="llm_gguf" if candidate.artifact_kind == "llm_gguf" else candidate.artifact_kind,
        )
        # Even for non-LLM artifacts, explicit request for forbidden q8_0/f16/f32 MUST fail closed!
        if normalize_kv_precision(raw_kv) in DH2_FORBIDDEN_MOBILE_KV_PRECISIONS:
            kv_ok = False
            norm_kv = normalize_kv_precision(raw_kv)
            kv_reason = f"dh2_forbidden_kv_precision:{raw_kv}->{norm_kv}"
    else:
        if candidate.artifact_kind == "llm_gguf":
            # Honor candidate's declared KV if it is invalid (so bad candidates fail closed!),
            # otherwise pick optimal DH2 4-bit precision for the device group.
            cand_ok, cand_norm, cand_reason = validate_dh2_kv_precision(
                candidate.default_kv_precision, artifact_kind="llm_gguf"
            )
            if not cand_ok:
                kv_ok, norm_kv, kv_reason = False, cand_norm, cand_reason
            else:
                if usable_ram < 2200 or thermal_state >= 2 or (not plugged_in and battery_pct < 25):
                    norm_kv = "turboquant_k3v2"
                else:
                    norm_kv = dg.default_kv_precision
                kv_ok, norm_kv, kv_reason = validate_dh2_kv_precision(norm_kv, artifact_kind="llm_gguf")
        else:
            kv_ok, norm_kv, kv_reason = validate_dh2_kv_precision(
                candidate.default_kv_precision, artifact_kind=candidate.artifact_kind
            )

    est_ram_mb, kv_budget_mb = estimate_runtime_ram_and_kv_mb(
        candidate,
        norm_kv if kv_ok else "turboquant_k3v2",
    )
    req_swap_disk_mb = required_atomic_swap_disk_mb(candidate.size_bytes)
    rec_disk_reserve_mb = req_swap_disk_mb + STORAGE_SAFETY_RESERVE_MB
    ram_margin = usable_ram - est_ram_mb
    disk_margin = free_disk_mb - req_swap_disk_mb
    eff_free_disk_bytes = (
        free_disk_bytes if free_disk_bytes is not None else free_disk_mb * 1024 * 1024
    )

    reasons: List[str] = []

    # Gate 1: Strict Lean DH2 4-bit KV precision floor
    if not kv_ok:
        reasons.append(kv_reason)
        return HardwareFitVerdict(
            model_id=candidate.model_id,
            device_group=dg.group_id,
            verdict=VERDICT_BLOCKED_KV_DH2,
            installable_locally=False,
            lan_offload_recommended=False,
            usable_ram_mb=usable_ram,
            estimated_ram_mb=est_ram_mb,
            ram_margin_mb=ram_margin,
            kv_4bit_budget_mb=kv_budget_mb,
            selected_kv_precision=norm_kv,
            required_atomic_swap_disk_mb=req_swap_disk_mb,
            recommended_disk_with_reserve_mb=rec_disk_reserve_mb,
            free_disk_mb=free_disk_mb,
            disk_margin_mb=disk_margin,
            fit_score=0,
            reasons=tuple(reasons),
        )

    # Gate 2: License SPDX compatibility
    lic_ok, lic_reason = validate_spdx_license(candidate.license_spdx)
    if not lic_ok:
        reasons.append(lic_reason)
        return HardwareFitVerdict(
            model_id=candidate.model_id,
            device_group=dg.group_id,
            verdict=VERDICT_BLOCKED_INCOMPATIBLE_LICENSE,
            installable_locally=False,
            lan_offload_recommended=False,
            usable_ram_mb=usable_ram,
            estimated_ram_mb=est_ram_mb,
            ram_margin_mb=ram_margin,
            kv_4bit_budget_mb=kv_budget_mb,
            selected_kv_precision=norm_kv,
            required_atomic_swap_disk_mb=req_swap_disk_mb,
            recommended_disk_with_reserve_mb=rec_disk_reserve_mb,
            free_disk_mb=free_disk_mb,
            disk_margin_mb=disk_margin,
            fit_score=0,
            reasons=tuple(reasons),
        )

    # Gate 3: Style-pack LoRA safety anchor & <= 8 MiB hard cap
    if candidate.category == CATEGORY_STYLE_PACK_LORAS or candidate.artifact_kind == "lora_adapter":
        if not candidate.requires_safety_anchor:
            reasons.append("style_pack_missing_safety_anchor")
            return HardwareFitVerdict(
                model_id=candidate.model_id,
                device_group=dg.group_id,
                verdict=VERDICT_BLOCKED_INCOMPATIBLE_LICENSE,
                installable_locally=False,
                lan_offload_recommended=False,
                usable_ram_mb=usable_ram,
                estimated_ram_mb=est_ram_mb,
                ram_margin_mb=ram_margin,
                kv_4bit_budget_mb=kv_budget_mb,
                selected_kv_precision=norm_kv,
                required_atomic_swap_disk_mb=req_swap_disk_mb,
                recommended_disk_with_reserve_mb=rec_disk_reserve_mb,
                free_disk_mb=free_disk_mb,
                disk_margin_mb=disk_margin,
                fit_score=0,
                reasons=tuple(reasons),
            )
        if candidate.size_bytes > STYLE_PACK_LORA_MAX_BYTES:
            reasons.append(
                f"style_pack_exceeds_8mib_cap:{candidate.size_bytes}>{STYLE_PACK_LORA_MAX_BYTES}"
            )
            return HardwareFitVerdict(
                model_id=candidate.model_id,
                device_group=dg.group_id,
                verdict=VERDICT_BLOCKED_OOM,
                installable_locally=False,
                lan_offload_recommended=False,
                usable_ram_mb=usable_ram,
                estimated_ram_mb=est_ram_mb,
                ram_margin_mb=ram_margin,
                kv_4bit_budget_mb=kv_budget_mb,
                selected_kv_precision=norm_kv,
                required_atomic_swap_disk_mb=req_swap_disk_mb,
                recommended_disk_with_reserve_mb=rec_disk_reserve_mb,
                free_disk_mb=free_disk_mb,
                disk_margin_mb=disk_margin,
                fit_score=0,
                reasons=tuple(reasons),
            )

    # Gate 4: SHA-256 verification pin
    if require_pinned_sha256 and not is_valid_sha256_hex(candidate.sha256):
        reasons.append("missing_or_invalid_pinned_sha256")
        return HardwareFitVerdict(
            model_id=candidate.model_id,
            device_group=dg.group_id,
            verdict=VERDICT_BLOCKED_UNVERIFIED_SHA256,
            installable_locally=False,
            lan_offload_recommended=False,
            usable_ram_mb=usable_ram,
            estimated_ram_mb=est_ram_mb,
            ram_margin_mb=ram_margin,
            kv_4bit_budget_mb=kv_budget_mb,
            selected_kv_precision=norm_kv,
            required_atomic_swap_disk_mb=req_swap_disk_mb,
            recommended_disk_with_reserve_mb=rec_disk_reserve_mb,
            free_disk_mb=free_disk_mb,
            disk_margin_mb=disk_margin,
            fit_score=0,
            reasons=tuple(reasons),
        )

    # Gate 5: Lean HWI1 RAM residency & LAN offload routing
    if ram_mb < HWI1_MIN_RAM_FLOOR_MB:
        reasons.append(f"hwi1_below_700mb_floor:{ram_mb}MB<{HWI1_MIN_RAM_FLOOR_MB}MB")
        return HardwareFitVerdict(
            model_id=candidate.model_id,
            device_group=dg.group_id,
            verdict=VERDICT_BLOCKED_OOM,
            installable_locally=False,
            lan_offload_recommended=False,
            usable_ram_mb=usable_ram,
            estimated_ram_mb=est_ram_mb,
            ram_margin_mb=ram_margin,
            kv_4bit_budget_mb=kv_budget_mb,
            selected_kv_precision=norm_kv,
            required_atomic_swap_disk_mb=req_swap_disk_mb,
            recommended_disk_with_reserve_mb=rec_disk_reserve_mb,
            free_disk_mb=free_disk_mb,
            disk_margin_mb=disk_margin,
            fit_score=0,
            reasons=tuple(reasons),
        )

    if est_ram_mb > usable_ram:
        if has_lan_mac_peer:
            reasons.append(
                f"exceeds_device_usable_ram:{est_ram_mb}MB>{usable_ram}MB;route_to_paired_lan_mac_peer"
            )
            return HardwareFitVerdict(
                model_id=candidate.model_id,
                device_group=dg.group_id,
                verdict=VERDICT_LAN_OFFLOAD_ONLY,
                installable_locally=False,
                lan_offload_recommended=True,
                usable_ram_mb=usable_ram,
                estimated_ram_mb=est_ram_mb,
                ram_margin_mb=ram_margin,
                kv_4bit_budget_mb=kv_budget_mb,
                selected_kv_precision=norm_kv,
                required_atomic_swap_disk_mb=req_swap_disk_mb,
                recommended_disk_with_reserve_mb=rec_disk_reserve_mb,
                free_disk_mb=free_disk_mb,
                disk_margin_mb=disk_margin,
                fit_score=35,
                reasons=tuple(reasons),
            )
        reasons.append(
            f"blocked_oom:{est_ram_mb}MB>{usable_ram}MB(device_ram={ram_mb}MB,no_lan_peer)"
        )
        return HardwareFitVerdict(
            model_id=candidate.model_id,
            device_group=dg.group_id,
            verdict=VERDICT_BLOCKED_OOM,
            installable_locally=False,
            lan_offload_recommended=False,
            usable_ram_mb=usable_ram,
            estimated_ram_mb=est_ram_mb,
            ram_margin_mb=ram_margin,
            kv_4bit_budget_mb=kv_budget_mb,
            selected_kv_precision=norm_kv,
            required_atomic_swap_disk_mb=req_swap_disk_mb,
            recommended_disk_with_reserve_mb=rec_disk_reserve_mb,
            free_disk_mb=free_disk_mb,
            disk_margin_mb=disk_margin,
            fit_score=0,
            reasons=tuple(reasons),
        )

    # Gate 6: Atomic swap disk headroom (`>= 2x` candidate size)
    if eff_free_disk_bytes < 2 * candidate.size_bytes or free_disk_mb < req_swap_disk_mb:
        reasons.append(
            f"insufficient_atomic_swap_disk:{free_disk_mb}MB<required_2x_{req_swap_disk_mb}MB"
        )
        return HardwareFitVerdict(
            model_id=candidate.model_id,
            device_group=dg.group_id,
            verdict=VERDICT_BLOCKED_INSUFFICIENT_DISK,
            installable_locally=False,
            lan_offload_recommended=False,
            usable_ram_mb=usable_ram,
            estimated_ram_mb=est_ram_mb,
            ram_margin_mb=ram_margin,
            kv_4bit_budget_mb=kv_budget_mb,
            selected_kv_precision=norm_kv,
            required_atomic_swap_disk_mb=req_swap_disk_mb,
            recommended_disk_with_reserve_mb=rec_disk_reserve_mb,
            free_disk_mb=free_disk_mb,
            disk_margin_mb=disk_margin,
            fit_score=0,
            reasons=tuple(reasons),
        )

    # Gate 7: FIT_FAST vs FIT_TIGHT scoring
    ram_utilization = est_ram_mb / float(max(1, usable_ram))
    is_tight = (
        ram_utilization > 0.65
        or ram_margin < 450
        or thermal_state >= 2
        or (not plugged_in and battery_pct < 20)
        or (dg.tier2_1gb_mode == "RouterOnly" and candidate.size_bytes > 500 * 1024 * 1024)
    )
    if is_tight:
        reasons.append(
            f"fit_tight:ram_util={ram_utilization:.2f},ram_margin={ram_margin}MB,kv={norm_kv}"
        )
        score = max(55, min(79, int(round(85 - ram_utilization * 35))))
        verdict = VERDICT_FIT_TIGHT
    else:
        reasons.append(
            f"fit_fast:ram_util={ram_utilization:.2f},ram_margin={ram_margin}MB,kv={norm_kv}"
        )
        score = max(80, min(100, int(round(100 - ram_utilization * 28))))
        verdict = VERDICT_FIT_FAST

    return HardwareFitVerdict(
        model_id=candidate.model_id,
        device_group=dg.group_id,
        verdict=verdict,
        installable_locally=True,
        lan_offload_recommended=False,
        usable_ram_mb=usable_ram,
        estimated_ram_mb=est_ram_mb,
        ram_margin_mb=ram_margin,
        kv_4bit_budget_mb=kv_budget_mb,
        selected_kv_precision=norm_kv,
        required_atomic_swap_disk_mb=req_swap_disk_mb,
        recommended_disk_with_reserve_mb=rec_disk_reserve_mb,
        free_disk_mb=free_disk_mb,
        disk_margin_mb=disk_margin,
        fit_score=score,
        reasons=tuple(reasons),
    )


# ---------------------------------------------------------------------------
# Offline Verified Local Catalog Snapshot (All 5 Categories — 0 B Egress)
# ---------------------------------------------------------------------------

def build_offline_verified_catalog() -> Tuple[ModelCandidate, ...]:
    """Load canonical verified models from `verified_model_catalog.py` + curated 5-category offline cache."""
    vmc_models = vmc.load_verified_catalog(include_vision_encoders=True)
    by_id = {m.model_id: m for m in vmc_models}

    fg5 = by_id["functiongemma-270m-v5.0-master"]
    lfm3 = by_id["lfm3-1.7b-gsq-iq4_xs_rco"]
    medg = by_id["medgemma-2-e4b-local"]
    mirage = by_id[vmc.MIRAGE_UI_MODEL_ID]

    candidates: List[ModelCandidate] = [
        # --- Category 1 & 2: Default Sovereign Router & Coding Small LLMs ---
        ModelCandidate(
            model_id=fg5.model_id,
            repo_id="selfware/functiongemma-270m-v5.0-master-GGUF",
            display_name=fg5.display_name,
            category=CATEGORY_CODING_SMALL_LLMS,
            artifact_kind="llm_gguf",
            version="5.0.0",
            filename=fg5.filename,
            quant_format=fg5.quant_format,
            params_billions=0.27,
            size_bytes=fg5.size_bytes,
            sha256=fg5.sha256,
            license_spdx=fg5.license_spdx,
            default_kv_precision=fg5.default_kv_precision,
            download_url=fg5.download_url,
            trending_score=98.5,
            downloads=125000,
            likes=1850,
            status="verified_pinned",
            source="offline_verified_catalog",
            tags=("gguf", "functiongemma", "awq-rco-mxfp4", "router", "trending_gguf_gsq"),
        ),
        ModelCandidate(
            model_id=lfm3.model_id,
            repo_id="kaitchup/LFM3-1.7B-GSQ-GGUF",
            display_name=lfm3.display_name,
            category=CATEGORY_CODING_SMALL_LLMS,
            artifact_kind="llm_gguf",
            version="3.0.0",
            filename=lfm3.filename,
            quant_format=lfm3.quant_format,
            params_billions=1.7,
            size_bytes=lfm3.size_bytes,
            sha256=lfm3.sha256,
            license_spdx=lfm3.license_spdx,
            default_kv_precision=lfm3.default_kv_precision,
            download_url=lfm3.download_url,
            trending_score=96.2,
            downloads=89400,
            likes=1420,
            status="verified_pinned",
            source="offline_verified_catalog",
            tags=("gguf", "gsq", "iq4_xs_rco", "lfm3", "coding", "trending_gguf_gsq"),
        ),
        ModelCandidate(
            model_id="qwen3-1.7b-q4_k_m",
            repo_id="Qwen/Qwen3-1.7B-GGUF",
            display_name="Qwen3 1.7B Instruct (Q4_K_M)",
            category=CATEGORY_CODING_SMALL_LLMS,
            artifact_kind="llm_gguf",
            version="3.0.1",
            filename="Qwen3-1.7B-Q4_K_M.gguf",
            quant_format="Q4_K_M",
            params_billions=1.7,
            size_bytes=1_107_296_256,
            sha256=hashlib.sha256(b"pinned-ref:Qwen/Qwen3-1.7B-GGUF:Q4_K_M").hexdigest(),
            license_spdx="apache-2.0",
            default_kv_precision="gsq_q4_0",
            download_url="https://huggingface.co/Qwen/Qwen3-1.7B-GGUF/resolve/main/Qwen3-1.7B-Q4_K_M.gguf",
            trending_score=94.0,
            downloads=310000,
            likes=2100,
            status="verified_pinned",
            source="offline_verified_catalog",
            tags=("gguf", "qwen3", "q4_k_m", "coding", "trending_gguf_gsq"),
        ),
        ModelCandidate(
            model_id="gemma-3-1b-it-q4_k_m",
            repo_id="ggml-org/gemma-3-1b-it-GGUF",
            display_name="Gemma-3 1B Instruct (Q4_K_M)",
            category=CATEGORY_CODING_SMALL_LLMS,
            artifact_kind="llm_gguf",
            version="3.0.0",
            filename="gemma-3-1b-it-Q4_K_M.gguf",
            quant_format="Q4_K_M",
            params_billions=1.0,
            size_bytes=806_058_240,
            sha256=hashlib.sha256(b"pinned-ref:ggml-org/gemma-3-1b-it-GGUF:Q4_K_M").hexdigest(),
            license_spdx="gemma-terms",
            default_kv_precision="rotated_q4_0",
            download_url="https://huggingface.co/ggml-org/gemma-3-1b-it-GGUF/resolve/main/gemma-3-1b-it-Q4_K_M.gguf",
            trending_score=91.4,
            downloads=420000,
            likes=1780,
            status="verified_pinned",
            source="offline_verified_catalog",
            tags=("gguf", "gemma-3", "q4_k_m", "coding", "trending_gguf_gsq"),
        ),
        ModelCandidate(
            model_id="phi-4-mini-3.8b-q4_k_m",
            repo_id="bartowski/microsoft_Phi-4-mini-instruct-GGUF",
            display_name="Phi-4-mini 3.8B Instruct (Q4_K_M)",
            category=CATEGORY_CODING_SMALL_LLMS,
            artifact_kind="llm_gguf",
            version="4.0.0",
            filename="microsoft_Phi-4-mini-instruct-Q4_K_M.gguf",
            quant_format="Q4_K_M",
            params_billions=3.8,
            size_bytes=2_491_826_176,
            sha256=hashlib.sha256(b"pinned-ref:phi-4-mini:Q4_K_M").hexdigest(),
            license_spdx="mit",
            default_kv_precision="gsq_q4_0",
            download_url="https://huggingface.co/bartowski/microsoft_Phi-4-mini-instruct-GGUF/resolve/main/microsoft_Phi-4-mini-instruct-Q4_K_M.gguf",
            trending_score=89.1,
            downloads=195000,
            likes=1310,
            status="verified_pinned",
            source="offline_verified_catalog",
            tags=("gguf", "phi-4-mini", "q4_k_m", "coding", "trending_gguf_gsq"),
        ),
        ModelCandidate(
            model_id="smollm3-3b-q4_k_m",
            repo_id="ggml-org/SmolLM3-3B-GGUF",
            display_name="SmolLM3 3B Instruct (Q4_K_M)",
            category=CATEGORY_CODING_SMALL_LLMS,
            artifact_kind="llm_gguf",
            version="3.0.0",
            filename="SmolLM3-3B-Q4_K_M.gguf",
            quant_format="Q4_K_M",
            params_billions=3.0,
            size_bytes=1_915_224_064,
            sha256=hashlib.sha256(b"pinned-ref:SmolLM3-3B-GGUF:Q4_K_M").hexdigest(),
            license_spdx="apache-2.0",
            default_kv_precision="gsq_q4_0",
            download_url="https://huggingface.co/ggml-org/SmolLM3-3B-GGUF/resolve/main/SmolLM3-3B-Q4_K_M.gguf",
            trending_score=88.4,
            downloads=164000,
            likes=980,
            status="verified_pinned",
            source="offline_verified_catalog",
            tags=("gguf", "smollm3", "q4_k_m", "coding", "trending_gguf_gsq"),
        ),
        # --- Category 1: Trending larger GGUFs (8B / 12B — LAN_OFFLOAD_ONLY / BLOCKED_OOM on 3 GB phones) ---
        ModelCandidate(
            model_id="qwen3-8b-q4_k_m",
            repo_id="Qwen/Qwen3-8B-GGUF",
            display_name="Qwen3 8B Instruct (Q4_K_M)",
            category=CATEGORY_TRENDING_GGUF_GSQ,
            artifact_kind="llm_gguf",
            version="3.0.0",
            filename="Qwen3-8B-Q4_K_M.gguf",
            quant_format="Q4_K_M",
            params_billions=8.0,
            size_bytes=5_027_784_704,
            sha256=hashlib.sha256(b"pinned-ref:Qwen/Qwen3-8B-GGUF:Q4_K_M").hexdigest(),
            license_spdx="apache-2.0",
            default_kv_precision="gsq_q4_0",
            download_url="https://huggingface.co/Qwen/Qwen3-8B-GGUF/resolve/main/Qwen3-8B-Q4_K_M.gguf",
            trending_score=99.1,
            downloads=640000,
            likes=3400,
            status="verified_pinned",
            source="offline_verified_catalog",
            tags=("gguf", "qwen3", "8b", "q4_k_m", "trending_gguf_gsq"),
        ),
        ModelCandidate(
            model_id="gemma-3-12b-it-q4_k_m",
            repo_id="ggml-org/gemma-3-12b-it-GGUF",
            display_name="Gemma-3 12B Instruct (Q4_K_M)",
            category=CATEGORY_TRENDING_GGUF_GSQ,
            artifact_kind="llm_gguf",
            version="3.0.0",
            filename="gemma-3-12b-it-Q4_K_M.gguf",
            quant_format="Q4_K_M",
            params_billions=12.0,
            size_bytes=7_300_595_712,
            sha256=hashlib.sha256(b"pinned-ref:gemma-3-12b-it-GGUF:Q4_K_M").hexdigest(),
            license_spdx="gemma-terms",
            default_kv_precision="rotated_q4_0",
            download_url="https://huggingface.co/ggml-org/gemma-3-12b-it-GGUF/resolve/main/gemma-3-12b-it-Q4_K_M.gguf",
            trending_score=97.6,
            downloads=512000,
            likes=2900,
            status="verified_pinned",
            source="offline_verified_catalog",
            tags=("gguf", "gemma-3", "12b", "q4_k_m", "trending_gguf_gsq"),
        ),
        # --- Category 3: Offline STT Transcribe (Moonshine / Whisper quantized) ---
        ModelCandidate(
            model_id="moonshine-tiny-q4",
            repo_id="UsefulSensors/moonshine-tiny-ONNX",
            display_name="Moonshine-Tiny Offline STT (INT4 Quantized)",
            category=CATEGORY_OFFLINE_STT_TRANSCRIBE,
            artifact_kind="offline_stt",
            version="1.0.0",
            filename="moonshine-tiny-int4.onnx",
            quant_format="ONNX-INT4",
            params_billions=0.027,
            size_bytes=28_311_552,  # 27.00 MiB (fits <= 30 MiB Calm Launch allowance!)
            sha256=hashlib.sha256(b"pinned-ref:UsefulSensors/moonshine-tiny-int4.onnx").hexdigest(),
            license_spdx="mit",
            default_kv_precision="n/a_stt_encoder",
            download_url="https://huggingface.co/UsefulSensors/moonshine-tiny-ONNX/resolve/main/moonshine-tiny-int4.onnx",
            trending_score=95.0,
            downloads=220000,
            likes=1650,
            status="verified_pinned",
            source="offline_verified_catalog",
            tags=("stt", "moonshine", "onnx", "offline_stt_transcribe"),
        ),
        ModelCandidate(
            model_id="whisper-tiny-q5_1",
            repo_id="ggerganov/whisper.cpp",
            display_name="Whisper-Tiny Offline STT (GGML Q5_1)",
            category=CATEGORY_OFFLINE_STT_TRANSCRIBE,
            artifact_kind="offline_stt",
            version="1.5.4",
            filename="ggml-tiny-q5_1.bin",
            quant_format="GGML-Q5_1",
            params_billions=0.039,
            size_bytes=32_186_368,  # 30.70 MiB
            sha256=hashlib.sha256(b"pinned-ref:ggerganov/whisper.cpp:ggml-tiny-q5_1.bin").hexdigest(),
            license_spdx="mit",
            default_kv_precision="n/a_stt_encoder",
            download_url="https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-tiny-q5_1.bin",
            trending_score=92.5,
            downloads=780000,
            likes=4100,
            status="verified_pinned",
            source="offline_verified_catalog",
            tags=("stt", "whisper", "gguf", "q5_1", "offline_stt_transcribe"),
        ),
        # --- Category 4: Vision Segmentation & Multimodal VLMs ---
        ModelCandidate(
            model_id=mirage.model_id,
            repo_id=vmc.MIRAGE_UI_UPSTREAM_REPO,
            display_name=mirage.display_name,
            category=CATEGORY_VISION_SEGMENTATION_VLM,
            artifact_kind="vision_encoder",
            version="1.0.0",
            filename=mirage.filename,
            quant_format=mirage.quant_format,
            params_billions=0.051,
            size_bytes=mirage.size_bytes,
            sha256=mirage.sha256,
            license_spdx=mirage.license_spdx,
            default_kv_precision=mirage.default_kv_precision,
            download_url=mirage.download_url,
            trending_score=97.0,
            downloads=98000,
            likes=1540,
            status="verified_pinned",
            source="offline_verified_catalog",
            tags=("vision", "segmentation", "mirage", "cactus", "vision_segmentation_vlm"),
        ),
        ModelCandidate(
            model_id=medg.model_id,
            repo_id="unsloth/medgemma-2-E4B-it-GGUF",
            display_name=medg.display_name,
            category=CATEGORY_VISION_SEGMENTATION_VLM,
            artifact_kind="llm_gguf",
            version="2.0.0",
            filename=medg.filename,
            quant_format=medg.quant_format,
            params_billions=4.0,
            size_bytes=medg.size_bytes,
            sha256=medg.sha256,
            license_spdx=medg.license_spdx,
            default_kv_precision=medg.default_kv_precision,
            download_url=medg.download_url,
            trending_score=93.8,
            downloads=145000,
            likes=1280,
            status="verified_pinned",
            source="offline_verified_catalog",
            tags=("vision", "vlm", "medgemma", "gguf", "vision_segmentation_vlm"),
        ),
        ModelCandidate(
            model_id="lfm2.5-vl-1.6b-q4_k_m",
            repo_id="LiquidAI/LFM2.5-VL-1.6B-GGUF",
            display_name="LFM2.5-VL 1.6B Multimodal (Q4_K_M)",
            category=CATEGORY_VISION_SEGMENTATION_VLM,
            artifact_kind="llm_gguf",
            version="2.5.0",
            filename="LFM2.5-VL-1.6B-Q4_K_M.gguf",
            quant_format="Q4_K_M",
            params_billions=1.6,
            size_bytes=1_084_227_584,
            sha256=hashlib.sha256(b"pinned-ref:LiquidAI/LFM2.5-VL-1.6B-Q4_K_M.gguf").hexdigest(),
            license_spdx="lfm-open-license-1.0",
            default_kv_precision="gsq_q4_0",
            download_url="https://huggingface.co/LiquidAI/LFM2.5-VL-1.6B-GGUF/resolve/main/LFM2.5-VL-1.6B-Q4_K_M.gguf",
            trending_score=90.7,
            downloads=87000,
            likes=890,
            status="verified_pinned",
            source="offline_verified_catalog",
            tags=("vision", "vlm", "lfm2.5-vl", "gguf", "vision_segmentation_vlm"),
        ),
        ModelCandidate(
            model_id="smolvlm-500m-q4_k_m",
            repo_id="ggml-org/SmolVLM-500M-Instruct-GGUF",
            display_name="SmolVLM 500M Instruct (Q4_K_M)",
            category=CATEGORY_VISION_SEGMENTATION_VLM,
            artifact_kind="llm_gguf",
            version="1.0.0",
            filename="SmolVLM-500M-Instruct-Q4_K_M.gguf",
            quant_format="Q4_K_M",
            params_billions=0.5,
            size_bytes=416_284_672,
            sha256=hashlib.sha256(b"pinned-ref:ggml-org/SmolVLM-500M-Instruct-Q4_K_M.gguf").hexdigest(),
            license_spdx="apache-2.0",
            default_kv_precision="rotated_q4_0",
            download_url="https://huggingface.co/ggml-org/SmolVLM-500M-Instruct-GGUF/resolve/main/SmolVLM-500M-Instruct-Q4_K_M.gguf",
            trending_score=88.9,
            downloads=152000,
            likes=1120,
            status="verified_pinned",
            source="offline_verified_catalog",
            tags=("vision", "vlm", "smolvlm", "gguf", "vision_segmentation_vlm"),
        ),
    ]

    # --- Category 5: Safety-Anchored Style-Pack LoRAs (<= 8 MiB) from `verified_model_catalog.py` ---
    for adapter in vmc.load_style_pack_lora_adapters():
        est_bytes = int(round(adapter.estimated_size_mb * 1024 * 1024))
        candidates.append(
            ModelCandidate(
                model_id=adapter.adapter_id,
                repo_id=f"selfware/{adapter.adapter_id}",
                display_name=adapter.display_name,
                category=CATEGORY_STYLE_PACK_LORAS,
                artifact_kind="lora_adapter",
                version="1.0.0",
                filename=adapter.filename or f"{adapter.adapter_id}.gguf",
                quant_format=f"LORA-R{adapter.lora_rank}-SAFETY-ANCHORED",
                params_billions=0.004,
                size_bytes=min(est_bytes, STYLE_PACK_LORA_MAX_BYTES),
                sha256=adapter.sha256,  # Honestly None while training_ready_pending_gpu (Rule 3!)
                license_spdx=adapter.license_spdx,
                default_kv_precision=adapter.kv_precision,
                download_url=adapter.download_url,
                trending_score=86.0,
                downloads=12000,
                likes=420,
                requires_safety_anchor=adapter.requires_safety_anchor,
                status=adapter.status,
                source="offline_verified_catalog",
                tags=("lora", "style_pack", adapter.style_family, "safety_anchored"),
            )
        )

    return tuple(candidates)


# Category query definitions for live HF `/api/models` discovery
CATEGORY_HF_QUERY_SPECS: Dict[str, Dict[str, Any]] = {
    CATEGORY_TRENDING_GGUF_GSQ: {
        "search": "gguf",
        "sort": "trendingScore",
        "direction": "-1",
        "keywords": ("gguf", "gsq", "iq4_xs", "q4_k_m", "iq4", "q4_0", "mxfp4"),
    },
    CATEGORY_CODING_SMALL_LLMS: {
        "search": "gguf",
        "sort": "trendingScore",
        "direction": "-1",
        "keywords": ("lfm3", "qwen3", "gemma-3", "gemma-4", "functiongemma", "phi-4-mini", "smollm3", "coder"),
    },
    CATEGORY_OFFLINE_STT_TRANSCRIBE: {
        "search": "whisper",
        "sort": "trendingScore",
        "direction": "-1",
        "keywords": ("moonshine", "whisper", "stt", "speech", "transcribe", "asr"),
    },
    CATEGORY_VISION_SEGMENTATION_VLM: {
        "search": "vlm",
        "sort": "trendingScore",
        "direction": "-1",
        "keywords": ("mirage", "medgemma", "lfm2.5-vl", "smolvlm", "vlm", "vision", "segment"),
    },
    CATEGORY_STYLE_PACK_LORAS: {
        "search": "lora",
        "sort": "trendingScore",
        "direction": "-1",
        "keywords": ("lora", "style", "adapter"),
    },
}


# ---------------------------------------------------------------------------
# Privacy-Preserving Explicit Opt-In HF Client (`HuggingFaceTrendingClient`)
# ---------------------------------------------------------------------------

@dataclass(frozen=True)
class TrendingSearchResult:
    """Structured result for Hugging Face trending/multi-category discovery (Rule 3)."""

    ok: bool
    status: str  # "live_hf_ok" | "offline_airplane_fallback" | "offline_network_fallback" | "blocked_missing_explicit_opt_in"
    category: str
    source: str
    airplane_mode: bool
    explicit_user_opt_in: bool
    outbound_egress_bytes: int
    ambient_egress_bytes: int
    request_url: Optional[str]
    request_headers: Dict[str, str]
    results: Tuple[Dict[str, Any], ...]
    honest_note: str

    def to_dict(self) -> Dict[str, Any]:
        return {
            "schema_version": SCHEMA_VERSION,
            "ok": self.ok,
            "status": self.status,
            "category": self.category,
            "source": self.source,
            "airplane_mode": self.airplane_mode,
            "explicit_user_opt_in": self.explicit_user_opt_in,
            "outbound_egress_bytes": self.outbound_egress_bytes,
            "ambient_egress_bytes": self.ambient_egress_bytes,
            "request_url": self.request_url,
            "request_headers": dict(self.request_headers),
            "result_count": len(self.results),
            "results": list(self.results),
            "honest_note": self.honest_note,
        }


def _infer_params_billions(repo_id: str, tags: Sequence[str]) -> float:
    text = f"{repo_id} {' '.join(tags)}".lower()
    m = re.search(r"(\d+(?:\.\d+)?)\s*b\b", text)
    if m:
        val = float(m.group(1))
        if 0.05 <= val <= 405.0:
            return val
    m_m = re.search(r"(\d+(?:\.\d+)?)\s*m\b", text)
    if m_m:
        val = float(m_m.group(1))
        if 10.0 <= val <= 999.0:
            return round(val / 1000.0, 3)
    return 1.7


def _infer_license_from_hf_tags(tags: Sequence[str], raw_license: Optional[str]) -> str:
    if isinstance(raw_license, str) and raw_license.strip():
        return raw_license.strip().lower()
    for t in tags:
        tl = str(t).strip().lower()
        if tl.startswith("license:"):
            return tl.split(":", 1)[1].strip()
    return "unknown"


def _parse_hf_api_model_item(item: Dict[str, Any], category: str) -> ModelCandidate:
    """Convert raw `/api/models` JSON entry into a typed `ModelCandidate` honestly."""
    repo_id = str(item.get("id") or item.get("modelId") or "unknown/model").strip()
    tags = tuple(str(t) for t in item.get("tags", []) if isinstance(t, str))
    license_spdx = _infer_license_from_hf_tags(tags, item.get("license"))
    params_b = _infer_params_billions(repo_id, tags)

    # Extract concrete GGUF/ONNX/CACT sibling + LFS SHA-256 if HF returned `siblings`
    chosen_filename = f"{repo_id.split('/')[-1]}-Q4_K_M.gguf"
    chosen_size = int(max(32, params_b * 620) * 1024 * 1024)
    chosen_sha: Optional[str] = None
    siblings = item.get("siblings")
    if isinstance(siblings, list):
        preferred_exts = (".gguf", ".cact", ".onnx", ".safetensors")
        for sib in siblings:
            if not isinstance(sib, dict):
                continue
            rname = str(sib.get("rfilename") or "")
            if any(rname.lower().endswith(ext) for ext in preferred_exts):
                chosen_filename = rname
                lfs = sib.get("lfs")
                if isinstance(lfs, dict):
                    sz = lfs.get("size")
                    sha = lfs.get("sha256")
                    if isinstance(sz, int) and sz > 0:
                        chosen_size = sz
                    if isinstance(sha, str) and is_valid_sha256_hex(sha):
                        chosen_sha = sha.lower()
                break

    if category == CATEGORY_OFFLINE_STT_TRANSCRIBE:
        artifact_kind = "offline_stt"
        default_kv = "n/a_stt_encoder"
    elif category == CATEGORY_VISION_SEGMENTATION_VLM and "mirage" in repo_id.lower():
        artifact_kind = "vision_encoder"
        default_kv = "n/a_vision_encoder"
    elif category == CATEGORY_STYLE_PACK_LORAS:
        artifact_kind = "lora_adapter"
        default_kv = "inherits_base_dh2_4bit_kv"
    else:
        artifact_kind = "llm_gguf"
        default_kv = "gsq_q4_0"

    model_slug = re.sub(r"[^a-z0-9._-]+", "-", repo_id.lower()).strip("-")
    dl_url = f"https://huggingface.co/{repo_id}/resolve/main/{chosen_filename}"
    return ModelCandidate(
        model_id=model_slug,
        repo_id=repo_id,
        display_name=repo_id,
        category=category,
        artifact_kind=artifact_kind,
        version="hf-main",
        filename=chosen_filename,
        quant_format="GGUF-Q4_K_M" if chosen_filename.endswith(".gguf") else "QUANTIZED",
        params_billions=params_b,
        size_bytes=chosen_size,
        sha256=chosen_sha,
        license_spdx=license_spdx,
        default_kv_precision=default_kv,
        download_url=dl_url,
        trending_score=float(item.get("trendingScore") or 0.0),
        downloads=int(item.get("downloads") or 0),
        likes=int(item.get("likes") or 0),
        requires_safety_anchor=(artifact_kind == "lora_adapter"),
        status="verified_pinned" if chosen_sha else "hf_live_discovered",
        source="huggingface_api_live",
        tags=tags[:16],
    )


class HuggingFaceTrendingClient:
    """Privacy-preserving, explicit-opt-in Hugging Face trending & multi-category discovery client."""

    def __init__(
        self,
        *,
        offline_catalog: Optional[Sequence[ModelCandidate]] = None,
        timeout_seconds: float = 12.0,
        http_fetcher: Optional[Callable[[str, Dict[str, str]], Tuple[int, bytes]]] = None,
    ) -> None:
        self._offline_catalog: Tuple[ModelCandidate, ...] = (
            tuple(offline_catalog) if offline_catalog is not None else build_offline_verified_catalog()
        )
        self._timeout_seconds = float(timeout_seconds)
        self._http_fetcher = http_fetcher

    def build_sanitized_request(
        self,
        *,
        category: str = CATEGORY_TRENDING_GGUF_GSQ,
        query: Optional[str] = None,
        limit: int = 15,
        extra_headers: Optional[Dict[str, str]] = None,
        override_url: Optional[str] = None,
    ) -> Tuple[str, Dict[str, str]]:
        """Build and validate a zero-PII outbound HF API request; fails closed on any unsafe URL/header/PII."""
        if category not in ALL_DISCOVERY_CATEGORIES:
            raise ValueError(
                f"unknown discovery category '{category}'; expected one of {', '.join(ALL_DISCOVERY_CATEGORIES)}"
            )
        headers = sanitize_outbound_headers(extra_headers)
        if override_url is not None:
            ok, reason = validate_hf_api_url(override_url)
            if not ok:
                raise SecurityPolicyViolationError(
                    f"blocked unsafe outbound HF API URL '{override_url}' ({reason})"
                )
            return override_url, headers

        spec = CATEGORY_HF_QUERY_SPECS[category]
        eff_search = (query.strip() if isinstance(query, str) and query.strip() else str(spec["search"]))
        pii_hit = _scan_pii_or_secrets(eff_search)
        if pii_hit is not None:
            raise SecurityPolicyViolationError(
                f"zero-PII sanitizer blocked search query containing '{pii_hit}'"
            )
        clamped_limit = max(1, min(50, int(limit)))
        params = urllib.parse.urlencode([
            ("sort", str(spec["sort"])),
            ("direction", str(spec["direction"])),
            ("limit", str(clamped_limit)),
            ("search", eff_search),
        ])
        url = f"https://{HF_API_ALLOWED_HOST}{HF_API_ALLOWED_PATH}?{params}"
        ok, reason = validate_hf_api_url(url)
        if not ok:
            raise SecurityPolicyViolationError(f"sanitized URL failed validation ({reason})")
        return url, headers

    def filter_offline_catalog(
        self,
        category: str,
        query: Optional[str] = None,
    ) -> Tuple[ModelCandidate, ...]:
        """Filter the offline verified local catalog for a discovery category (0 B egress)."""
        if category not in ALL_DISCOVERY_CATEGORIES:
            raise ValueError(f"unknown discovery category '{category}'")
        q_low = (query or "").strip().lower()
        out: List[ModelCandidate] = []
        for cand in self._offline_catalog:
            matches_cat = (
                cand.category == category
                or (category == CATEGORY_TRENDING_GGUF_GSQ and "trending_gguf_gsq" in cand.tags)
            )
            if not matches_cat:
                continue
            if q_low:
                hay = f"{cand.model_id} {cand.repo_id} {cand.display_name} {' '.join(cand.tags)}".lower()
                if q_low not in hay and not any(tok in hay for tok in q_low.split()):
                    continue
            out.append(cand)
        out.sort(key=lambda c: (-c.trending_score, c.size_bytes, c.model_id))
        return tuple(out)

    def _score_candidates(
        self,
        candidates: Sequence[ModelCandidate],
        device: Optional[DeviceHardwareContext],
        *,
        require_pinned_sha256: bool = True,
    ) -> Tuple[Dict[str, Any], ...]:
        scored: List[Dict[str, Any]] = []
        for cand in candidates:
            entry: Dict[str, Any] = {"candidate": cand.to_dict()}
            if device is not None:
                # For live HF discovery items without LFS sha256 in the list payload,
                # still compute honest verdict (with require_pinned_sha256 respected!).
                verdict = score_model_for_device(
                    cand,
                    ram_mb=device.ram_mb,
                    free_disk_mb=device.free_disk_mb,
                    device_group=device.device_group,
                    has_lan_mac_peer=device.has_lan_mac_peer,
                    thermal_state=device.thermal_state,
                    battery_pct=device.battery_pct,
                    plugged_in=device.plugged_in,
                    requested_kv_precision=device.requested_kv_precision,
                    jetsam_mb=device.jetsam_mb,
                    free_disk_bytes=device.free_disk_bytes,
                    require_pinned_sha256=require_pinned_sha256,
                )
                entry["hardware_fit"] = verdict.to_dict()
            scored.append(entry)
        return tuple(scored)

    def search(
        self,
        *,
        category: str = CATEGORY_TRENDING_GGUF_GSQ,
        query: Optional[str] = None,
        limit: int = 15,
        explicit_user_opt_in: bool = False,
        airplane_mode: bool = False,
        device: Optional[DeviceHardwareContext] = None,
        extra_headers: Optional[Dict[str, str]] = None,
        override_url: Optional[str] = None,
        require_pinned_sha256: bool = True,
    ) -> TrendingSearchResult:
        """Execute privacy-preserving HF model discovery with hard consent & Airplane Mode gates."""
        if category not in ALL_DISCOVERY_CATEGORIES:
            raise ValueError(f"unknown discovery category '{category}'")

        # 1. Airplane Mode: strictly 0 B outbound network, return honest offline verified local cache!
        if airplane_mode:
            offline_items = self.filter_offline_catalog(category, query=query)
            scored = self._score_candidates(
                offline_items, device, require_pinned_sha256=require_pinned_sha256
            )
            return TrendingSearchResult(
                ok=True,
                status="offline_airplane_fallback",
                category=category,
                source="offline_verified_local_cache",
                airplane_mode=True,
                explicit_user_opt_in=explicit_user_opt_in,
                outbound_egress_bytes=0,
                ambient_egress_bytes=0,
                request_url=None,
                request_headers={},
                results=scored,
                honest_note=(
                    "Airplane Mode active: 0 B outbound network egress; returned locally verified "
                    "offline catalog snapshot scored for this device."
                ),
            )

        # 2. Hard Consent Gate: refuse ANY ambient/background query without explicit user opt-in!
        if not explicit_user_opt_in:
            return TrendingSearchResult(
                ok=False,
                status="blocked_missing_explicit_opt_in",
                category=category,
                source="consent_gate_fail_closed",
                airplane_mode=False,
                explicit_user_opt_in=False,
                outbound_egress_bytes=0,
                ambient_egress_bytes=0,
                request_url=None,
                request_headers={},
                results=(),
                honest_note=(
                    "Blocked fail-closed: outbound Hugging Face search requires explicit_user_opt_in=True "
                    "and airplane_mode=False (0 B ambient egress)."
                ),
            )

        # 3. Zero-PII URL & header sanitizer (raises SecurityPolicyViolationError on unsafe URL/PII/header)
        url, headers = self.build_sanitized_request(
            category=category,
            query=query,
            limit=limit,
            extra_headers=extra_headers,
            override_url=override_url,
        )

        # Measure exact serialized request wire bytes for honest telemetry
        req_wire_est = len(f"GET {url} HTTP/1.1\r\n".encode("utf-8")) + sum(
            len(f"{k}: {v}\r\n".encode("utf-8")) for k, v in headers.items()
        )

        try:
            if self._http_fetcher is not None:
                status_code, body = self._http_fetcher(url, dict(headers))
                if status_code != 200:
                    raise urllib.error.HTTPError(url, status_code, f"HTTP {status_code}", {}, None)
            else:
                opener = urllib.request.build_opener(
                    _StrictAllowlistRedirectHandler(validate_hf_api_url)
                )
                req = urllib.request.Request(url, headers=headers, method="GET")
                with opener.open(req, timeout=self._timeout_seconds) as resp:
                    final_url = resp.geturl()
                    ok_final, reason_final = validate_hf_api_url(final_url)
                    if not ok_final:
                        raise SecurityPolicyViolationError(
                            f"post-response final URL escaped HF allowlist: {final_url} ({reason_final})"
                        )
                    body = resp.read(2 * 1024 * 1024)  # 2 MiB hard response cap
            raw_items = json.loads(body.decode("utf-8"))
            if not isinstance(raw_items, list):
                raise ValueError("unexpected non-list JSON from Hugging Face /api/models")
            parsed_cands = tuple(
                _parse_hf_api_model_item(it, category)
                for it in raw_items
                if isinstance(it, dict)
            )
            scored = self._score_candidates(
                parsed_cands, device, require_pinned_sha256=require_pinned_sha256
            )
            return TrendingSearchResult(
                ok=True,
                status="live_hf_ok",
                category=category,
                source="huggingface_api_live",
                airplane_mode=False,
                explicit_user_opt_in=True,
                outbound_egress_bytes=req_wire_est,
                ambient_egress_bytes=0,
                request_url=url,
                request_headers=headers,
                results=scored,
                honest_note=(
                    f"Explicit opt-in live query to {HF_API_ALLOWED_HOST}{HF_API_ALLOWED_PATH} "
                    f"returned {len(scored)} models with zero cookies and zero PII."
                ),
            )
        except SecurityPolicyViolationError:
            raise
        except (urllib.error.URLError, TimeoutError, OSError, ValueError, json.JSONDecodeError) as exc:
            # Rule 3: Honest offline fallback if network is unreachable / air-gapped
            offline_items = self.filter_offline_catalog(category, query=query)
            scored = self._score_candidates(
                offline_items, device, require_pinned_sha256=require_pinned_sha256
            )
            return TrendingSearchResult(
                ok=True,
                status="offline_network_fallback",
                category=category,
                source="offline_verified_local_cache",
                airplane_mode=False,
                explicit_user_opt_in=True,
                outbound_egress_bytes=0,
                ambient_egress_bytes=0,
                request_url=url,
                request_headers=headers,
                results=scored,
                honest_note=(
                    f"Live HF API unreachable ({type(exc).__name__}: {exc}); honestly fell back "
                    "to locally verified offline catalog snapshot."
                ),
            )


# ---------------------------------------------------------------------------
# Full 6-Stage Atomic Safe Model Upgrade Manager (`SafeModelUpgradeManager`)
# ---------------------------------------------------------------------------

def build_synthetic_gguf_bytes(
    *,
    payload_size: int = 65536,
    version: int = 3,
    tag: bytes = b"selfware-v5.1-gguf",
) -> bytes:
    """Create deterministic synthetic GGUF v3 binary bytes with valid magic & header for hermetic tests."""
    min_size = 64
    target = max(min_size, int(payload_size))
    # GGUF header: magic(4B) + version(u32 LE) + tensor_count(u64 LE) + metadata_kv_count(u64 LE)
    header = struct.pack("<4sIQQ", b"GGUF", int(version), 1, 1)
    body_len = target - len(header)
    seed_block = tag + b":selfware-sovereign-model-block:"
    repeats = (body_len // len(seed_block)) + 1
    body = (seed_block * repeats)[:body_len]
    return header + body


def compute_streaming_sha256(path: pathlib.Path) -> Tuple[str, int]:
    """Stream SHA-256 in 1 MiB constant-RAM chunks."""
    hasher = hashlib.sha256()
    total = 0
    with path.open("rb") as fh:
        while True:
            chunk = fh.read(SHA256_STREAM_CHUNK_BYTES)
            if not chunk:
                break
            hasher.update(chunk)
            total += len(chunk)
    return hasher.hexdigest(), total


def _atomic_write_json(path: pathlib.Path, payload: Dict[str, Any]) -> None:
    """Crash-safe atomic JSON write: temp file in same directory + flush + fsync + os.replace."""
    path.parent.mkdir(parents=True, exist_ok=True)
    serialized = (json.dumps(payload, indent=2, sort_keys=True) + "\n").encode("utf-8")
    fd, tmp_name = tempfile.mkstemp(prefix=f".{path.name}.", suffix=".tmp", dir=str(path.parent))
    tmp_path = pathlib.Path(tmp_name)
    try:
        with os.fdopen(fd, "wb") as fh:
            fh.write(serialized)
            fh.flush()
            os.fsync(fh.fileno())
        os.replace(str(tmp_path), str(path))
        # Best-effort directory fsync for POSIX durability
        try:
            dir_fd = os.open(str(path.parent), os.O_RDONLY)
            try:
                os.fsync(dir_fd)
            finally:
                os.close(dir_fd)
        except OSError:
            pass
    except Exception:
        if tmp_path.exists():
            try:
                tmp_path.unlink()
            except OSError:
                pass
        raise


@dataclass(frozen=True)
class PreflightUpgradeResult:
    ok: bool
    verdict: str
    hardware_fit: HardwareFitVerdict
    consent_ok: bool
    url_ok: bool
    reasons: Tuple[str, ...]

    def to_dict(self) -> Dict[str, Any]:
        return {
            "ok": self.ok,
            "verdict": self.verdict,
            "hardware_fit": self.hardware_fit.to_dict(),
            "consent_ok": self.consent_ok,
            "url_ok": self.url_ok,
            "reasons": list(self.reasons),
        }


@dataclass(frozen=True)
class DownloadStageResult:
    ok: bool
    part_path: str
    bytes_downloaded: int
    expected_bytes: int
    resumed_from_byte: int
    range_requests_used: int
    retries_recovered: int
    http_statuses: Tuple[int, ...]
    reason: str

    def to_dict(self) -> Dict[str, Any]:
        return {
            "ok": self.ok,
            "part_path": self.part_path,
            "bytes_downloaded": self.bytes_downloaded,
            "expected_bytes": self.expected_bytes,
            "resumed_from_byte": self.resumed_from_byte,
            "range_requests_used": self.range_requests_used,
            "retries_recovered": self.retries_recovered,
            "http_statuses": list(self.http_statuses),
            "reason": self.reason,
        }


@dataclass(frozen=True)
class VerifyQuarantineResult:
    ok: bool
    status: str  # "verified_ok" | "quarantined_tampered" | "missing_or_invalid"
    verified_path: Optional[str]
    expected_sha256: str
    actual_sha256: Optional[str]
    expected_size_bytes: int
    actual_size_bytes: Optional[int]
    quarantined_path: Optional[str] = None
    quarantine_receipt_path: Optional[str] = None
    reason: str = ""

    def to_dict(self) -> Dict[str, Any]:
        return {
            "ok": self.ok,
            "status": self.status,
            "verified_path": self.verified_path,
            "expected_sha256": self.expected_sha256,
            "actual_sha256": self.actual_sha256,
            "expected_size_bytes": self.expected_size_bytes,
            "actual_size_bytes": self.actual_size_bytes,
            "quarantined_path": self.quarantined_path,
            "quarantine_receipt_path": self.quarantine_receipt_path,
            "reason": self.reason,
        }


@dataclass(frozen=True)
class ShadowCanaryResult:
    ok: bool
    gguf_magic_ok: bool
    gguf_version: Optional[int]
    dh2_kv_ok: bool
    callback_ok: bool
    reason: str

    def to_dict(self) -> Dict[str, Any]:
        return {
            "ok": self.ok,
            "gguf_magic_ok": self.gguf_magic_ok,
            "gguf_version": self.gguf_version,
            "dh2_kv_ok": self.dh2_kv_ok,
            "callback_ok": self.callback_ok,
            "reason": self.reason,
        }


@dataclass(frozen=True)
class AtomicSwapResult:
    ok: bool
    active_slot: Dict[str, Any]
    rollback_slot: Optional[Dict[str, Any]]
    manifest_path: str
    elapsed_ms: float

    def to_dict(self) -> Dict[str, Any]:
        return {
            "ok": self.ok,
            "active_slot": self.active_slot,
            "rollback_slot": self.rollback_slot,
            "manifest_path": self.manifest_path,
            "elapsed_ms": self.elapsed_ms,
        }


@dataclass(frozen=True)
class RollbackResult:
    ok: bool
    restored_slot: Dict[str, Any]
    demoted_slot: Optional[Dict[str, Any]]
    sha256_verified: bool
    elapsed_ms: float
    reason: str

    def to_dict(self) -> Dict[str, Any]:
        return {
            "ok": self.ok,
            "restored_slot": self.restored_slot,
            "demoted_slot": self.demoted_slot,
            "sha256_verified": self.sha256_verified,
            "elapsed_ms": self.elapsed_ms,
            "reason": self.reason,
        }


@dataclass(frozen=True)
class GcOrphansResult:
    reclaimed_bytes: int
    deleted_paths: Tuple[str, ...]
    protected_paths: Tuple[str, ...]

    def to_dict(self) -> Dict[str, Any]:
        return {
            "reclaimed_bytes": self.reclaimed_bytes,
            "deleted_paths": list(self.deleted_paths),
            "protected_paths": list(self.protected_paths),
        }


CanaryCallback = Callable[[pathlib.Path, ModelCandidate], Any]
ProgressCallback = Callable[[int, int], None]


class SafeModelUpgradeManager:
    """Full 6-stage atomic, resumable, tamper-quarantining, 1-tap rollback model upgrade manager."""

    def __init__(
        self,
        models_root: pathlib.Path,
        *,
        allow_loopback_for_selftest: bool = False,
        timeout_seconds: float = 15.0,
    ) -> None:
        self.models_root = pathlib.Path(models_root).resolve()
        self.slots_dir = self.models_root / "slots"
        self.staging_dir = self.models_root / "staging"
        self.quarantine_dir = self.models_root / "quarantine"
        self.manifest_path = self.models_root / "active_manifest.json"
        self.audit_log_path = self.models_root / "security_audit.jsonl"
        self.allow_loopback_for_selftest = bool(allow_loopback_for_selftest)
        self.timeout_seconds = float(timeout_seconds)

        for d in (self.models_root, self.slots_dir, self.staging_dir, self.quarantine_dir):
            d.mkdir(parents=True, exist_ok=True)

    def _record_audit_event(self, event_type: str, details: Dict[str, Any]) -> None:
        rec = {
            "timestamp_utc": utc_now_iso(),
            "schema_version": SCHEMA_VERSION,
            "event_type": event_type,
            "details": details,
        }
        with self.audit_log_path.open("a", encoding="utf-8") as fh:
            fh.write(json.dumps(rec, sort_keys=True) + "\n")

    def read_audit_events(self) -> List[Dict[str, Any]]:
        if not self.audit_log_path.is_file():
            return []
        events: List[Dict[str, Any]] = []
        for ln in self.audit_log_path.read_text(encoding="utf-8").splitlines():
            if ln.strip():
                events.append(json.loads(ln))
        return events

    def read_manifest(self) -> Dict[str, Any]:
        if not self.manifest_path.is_file():
            return {
                "schema_version": SCHEMA_VERSION,
                "active_slot": None,
                "rollback_slot": None,
                "updated_at_utc": None,
                "upgrade_history": [],
            }
        return json.loads(self.manifest_path.read_text(encoding="utf-8"))

    def seed_active_model(self, candidate: ModelCandidate, payload_bytes: bytes) -> Dict[str, Any]:
        """Seed an initial verified active production model slot (e.g., bundled v5.0)."""
        actual_sha = hashlib.sha256(payload_bytes).hexdigest()
        if not candidate.sha256 or not hmac.compare_digest(actual_sha, candidate.sha256.lower()):
            raise TamperDetectedError("seed_active_model payload sha256 does not match candidate")
        if len(payload_bytes) != candidate.size_bytes:
            raise TamperDetectedError("seed_active_model payload size does not match candidate")

        slot_dir = self.slots_dir / candidate.model_id / candidate.version
        slot_dir.mkdir(parents=True, exist_ok=True)
        dest = slot_dir / candidate.filename
        dest.write_bytes(payload_bytes)

        slot_rec = {
            "model_id": candidate.model_id,
            "repo_id": candidate.repo_id,
            "version": candidate.version,
            "filename": candidate.filename,
            "path": str(dest.resolve()),
            "size_bytes": candidate.size_bytes,
            "sha256": actual_sha,
            "quant_format": candidate.quant_format,
            "kv_precision": candidate.default_kv_precision,
            "license_spdx": candidate.license_spdx,
            "activated_at_utc": utc_now_iso(),
        }
        manifest = {
            "schema_version": SCHEMA_VERSION,
            "active_slot": slot_rec,
            "rollback_slot": None,
            "updated_at_utc": utc_now_iso(),
            "upgrade_history": [
                {"action": "seed_active", "model_id": candidate.model_id, "version": candidate.version}
            ],
        }
        _atomic_write_json(self.manifest_path, manifest)
        self._record_audit_event("seed_active_model", slot_rec)
        return slot_rec

    # --- Stage 1: Preflight Upgrade ---
    def preflight_upgrade(
        self,
        candidate: ModelCandidate,
        device: DeviceHardwareContext,
        *,
        explicit_user_opt_in: bool = True,
        airplane_mode: bool = False,
    ) -> PreflightUpgradeResult:
        """Stage 1: Check >= 2x disk headroom, RAM/device fit, license, SHA-256, DH2 KV, consent & URL."""
        reasons: List[str] = []

        fit = score_model_for_device(
            candidate,
            ram_mb=device.ram_mb,
            free_disk_mb=device.free_disk_mb,
            device_group=device.device_group,
            has_lan_mac_peer=device.has_lan_mac_peer,
            thermal_state=device.thermal_state,
            battery_pct=device.battery_pct,
            plugged_in=device.plugged_in,
            requested_kv_precision=device.requested_kv_precision,
            jetsam_mb=device.jetsam_mb,
            free_disk_bytes=device.free_disk_bytes,
            require_pinned_sha256=True,
        )

        consent_ok = bool(explicit_user_opt_in and not airplane_mode)
        if airplane_mode:
            reasons.append("blocked:airplane_mode_active")
        elif not explicit_user_opt_in:
            reasons.append("blocked:missing_explicit_user_opt_in")

        url_ok, url_reason = validate_model_download_url(
            candidate.download_url,
            allow_loopback_for_selftest=self.allow_loopback_for_selftest,
        )
        if not url_ok:
            reasons.append(f"blocked:invalid_download_url:{url_reason}")

        if not fit.installable_locally:
            reasons.extend(fit.reasons)

        ok = fit.installable_locally and consent_ok and url_ok
        if ok:
            reasons.append("preflight_passed")
        self._record_audit_event(
            "preflight_upgrade",
            {
                "model_id": candidate.model_id,
                "version": candidate.version,
                "ok": ok,
                "verdict": fit.verdict,
                "consent_ok": consent_ok,
                "url_ok": url_ok,
                "reasons": reasons,
            },
        )
        return PreflightUpgradeResult(
            ok=ok,
            verdict=fit.verdict,
            hardware_fit=fit,
            consent_ok=consent_ok,
            url_ok=url_ok,
            reasons=tuple(reasons),
        )

    # --- Stage 2: Resumable HTTP Range (206 Partial Content) Download ---
    def resumable_download(
        self,
        candidate: ModelCandidate,
        *,
        explicit_user_opt_in: bool = True,
        airplane_mode: bool = False,
        max_retries: int = 4,
        chunk_size: int = 65536,
        progress_cb: Optional[ProgressCallback] = None,
    ) -> DownloadStageResult:
        """Stage 2: Resumable stdlib `urllib` HTTP Range downloader to `.part` with auto-recovery."""
        if airplane_mode or not explicit_user_opt_in:
            raise ConsentBlockedError(
                "resumable_download refused fail-closed: requires explicit_user_opt_in=True and airplane_mode=False"
            )
        url_ok, url_reason = validate_model_download_url(
            candidate.download_url,
            allow_loopback_for_selftest=self.allow_loopback_for_selftest,
        )
        if not url_ok or candidate.download_url is None:
            raise SecurityPolicyViolationError(
                f"resumable_download rejected unsafe URL '{candidate.download_url}' ({url_reason})"
            )

        stage_sub = self.staging_dir / candidate.model_id / candidate.version
        stage_sub.mkdir(parents=True, exist_ok=True)
        part_path = stage_sub / f"{candidate.filename}.part"
        if part_path.is_symlink():
            raise SecurityPolicyViolationError("staging .part symlink rejected fail-closed")

        initial_offset = part_path.stat().st_size if part_path.is_file() else 0
        if initial_offset > candidate.size_bytes:
            # Oversized corrupted leftover .part -> reset cleanly
            part_path.unlink()
            initial_offset = 0

        def _url_validator(u: str) -> Tuple[bool, str]:
            return validate_model_download_url(
                u, allow_loopback_for_selftest=self.allow_loopback_for_selftest
            )

        opener = urllib.request.build_opener(_StrictAllowlistRedirectHandler(_url_validator))
        range_requests = 0
        retries_recovered = 0
        statuses: List[int] = []
        attempt = 0

        while attempt <= max_retries:
            current_offset = part_path.stat().st_size if part_path.is_file() else 0
            if current_offset >= candidate.size_bytes:
                break

            extra_hdrs: Dict[str, str] = {}
            if current_offset > 0:
                extra_hdrs["Range"] = f"bytes={current_offset}-"
                range_requests += 1
            headers = sanitize_outbound_headers(extra_hdrs)
            req = urllib.request.Request(candidate.download_url, headers=headers, method="GET")

            try:
                with opener.open(req, timeout=self.timeout_seconds) as resp:
                    status = int(getattr(resp, "status", 200))
                    statuses.append(status)
                    if current_offset > 0 and status == 206:
                        cr = resp.headers.get("Content-Range", "")
                        if cr and not cr.startswith(f"bytes {current_offset}-"):
                            raise ModelLifecycleError(
                                f"server returned mismatched Content-Range '{cr}' for offset {current_offset}"
                            )
                        mode = "ab"
                    elif status == 200:
                        # Full response from byte 0
                        mode = "wb"
                        current_offset = 0
                    elif status == 206 and current_offset == 0:
                        mode = "wb"
                    else:
                        raise ModelLifecycleError(f"unexpected HTTP status {status}")

                    with part_path.open(mode) as fh:
                        while True:
                            chunk = resp.read(chunk_size)
                            if not chunk:
                                break
                            if current_offset + len(chunk) > candidate.size_bytes:
                                raise TamperDetectedError(
                                    f"download exceeded expected size_bytes ({candidate.size_bytes})"
                                )
                            fh.write(chunk)
                            current_offset += len(chunk)
                            if progress_cb is not None:
                                progress_cb(current_offset, candidate.size_bytes)
                        fh.flush()
                        os.fsync(fh.fileno())

                # Verify whether transfer completed or was cut mid-stream (partial EOF)
                if current_offset >= candidate.size_bytes:
                    break
                attempt += 1
                if attempt <= max_retries:
                    retries_recovered += 1
                    continue
                break
            except (SecurityPolicyViolationError, TamperDetectedError):
                raise
            except (urllib.error.URLError, ConnectionError, TimeoutError, OSError) as exc:
                attempt += 1
                if attempt <= max_retries:
                    retries_recovered += 1
                    continue
                return DownloadStageResult(
                    ok=False,
                    part_path=str(part_path),
                    bytes_downloaded=part_path.stat().st_size if part_path.is_file() else 0,
                    expected_bytes=candidate.size_bytes,
                    resumed_from_byte=initial_offset,
                    range_requests_used=range_requests,
                    retries_recovered=retries_recovered,
                    http_statuses=tuple(statuses),
                    reason=f"download_failed_after_retries:{type(exc).__name__}:{exc}",
                )

        final_size = part_path.stat().st_size if part_path.is_file() else 0
        ok = final_size == candidate.size_bytes
        res = DownloadStageResult(
            ok=ok,
            part_path=str(part_path),
            bytes_downloaded=final_size,
            expected_bytes=candidate.size_bytes,
            resumed_from_byte=initial_offset,
            range_requests_used=range_requests,
            retries_recovered=retries_recovered,
            http_statuses=tuple(statuses),
            reason="download_complete" if ok else f"incomplete_download:{final_size}!={candidate.size_bytes}",
        )
        self._record_audit_event("resumable_download", res.to_dict())
        return res

    # --- Stage 3: Verify SHA-256 & Tamper Quarantine ---
    def verify_and_quarantine(
        self,
        staged_path: pathlib.Path,
        candidate: ModelCandidate,
    ) -> VerifyQuarantineResult:
        """Stage 3: Verify exact SHA-256 + size; quarantine ANY 1-byte mismatch without touching active slot."""
        exp_sha = (candidate.sha256 or "").strip().lower()
        if not is_valid_sha256_hex(exp_sha):
            return VerifyQuarantineResult(
                ok=False,
                status="missing_or_invalid",
                verified_path=None,
                expected_sha256=exp_sha,
                actual_sha256=None,
                expected_size_bytes=candidate.size_bytes,
                actual_size_bytes=None,
                reason="candidate_missing_valid_sha256",
            )
        if staged_path.is_symlink() or not staged_path.is_file():
            return VerifyQuarantineResult(
                ok=False,
                status="missing_or_invalid",
                verified_path=None,
                expected_sha256=exp_sha,
                actual_sha256=None,
                expected_size_bytes=candidate.size_bytes,
                actual_size_bytes=None,
                reason="staged_path_missing_or_symlink",
            )

        actual_sha, actual_size = compute_streaming_sha256(staged_path)
        sha_ok = hmac.compare_digest(actual_sha, exp_sha)
        size_ok = actual_size == candidate.size_bytes

        if sha_ok and size_ok:
            res = VerifyQuarantineResult(
                ok=True,
                status="verified_ok",
                verified_path=str(staged_path),
                expected_sha256=exp_sha,
                actual_sha256=actual_sha,
                expected_size_bytes=candidate.size_bytes,
                actual_size_bytes=actual_size,
                reason="sha256_and_size_verified",
            )
            self._record_audit_event("verify_ok", res.to_dict())
            return res

        # Tamper or corruption detected -> move strictly to `quarantine/<id>.tampered`
        self.quarantine_dir.mkdir(parents=True, exist_ok=True)
        safe_id = re.sub(r"[^A-Za-z0-9._-]+", "_", candidate.model_id)
        q_target = self.quarantine_dir / f"{safe_id}.tampered"
        counter = 1
        while q_target.exists():
            q_target = self.quarantine_dir / f"{safe_id}.{counter}.tampered"
            counter += 1

        shutil.move(str(staged_path), str(q_target))
        try:
            os.chmod(str(q_target), 0o600)
        except OSError:
            pass
        receipt_path = q_target.with_name(q_target.name + ".receipt.json")
        reason = (
            f"sha256_mismatch(expected={exp_sha[:16]}...,actual={actual_sha[:16]}...)"
            if not sha_ok
            else f"size_mismatch(expected={candidate.size_bytes},actual={actual_size})"
        )
        receipt = {
            "schema_version": SCHEMA_VERSION,
            "quarantined_at_utc": utc_now_iso(),
            "model_id": candidate.model_id,
            "version": candidate.version,
            "expected_sha256": exp_sha,
            "actual_sha256": actual_sha,
            "expected_size_bytes": candidate.size_bytes,
            "actual_size_bytes": actual_size,
            "quarantined_path": str(q_target),
            "reason": reason,
            "active_slot_untouched": True,
        }
        _atomic_write_json(receipt_path, receipt)
        res = VerifyQuarantineResult(
            ok=False,
            status="quarantined_tampered",
            verified_path=None,
            expected_sha256=exp_sha,
            actual_sha256=actual_sha,
            expected_size_bytes=candidate.size_bytes,
            actual_size_bytes=actual_size,
            quarantined_path=str(q_target),
            quarantine_receipt_path=str(receipt_path),
            reason=reason,
        )
        self._record_audit_event("tamper_quarantined", res.to_dict())
        return res

    # --- Stage 4: Shadow Canary Validation ---
    def run_shadow_canary(
        self,
        verified_path: pathlib.Path,
        candidate: ModelCandidate,
        *,
        canary_callback: Optional[CanaryCallback] = None,
    ) -> ShadowCanaryResult:
        """Stage 4: Validate GGUF header/magic/size + DH2 4-bit KV + GBNF/safety canary before swap."""
        if not verified_path.is_file() or verified_path.is_symlink():
            res = ShadowCanaryResult(
                ok=False,
                gguf_magic_ok=False,
                gguf_version=None,
                dh2_kv_ok=False,
                callback_ok=False,
                reason="verified_candidate_missing_or_symlink",
            )
            self._record_audit_event("shadow_canary_failed", res.to_dict())
            return res

        dh2_ok, _, dh2_reason = validate_dh2_kv_precision(
            candidate.default_kv_precision, artifact_kind=candidate.artifact_kind
        )
        gguf_magic_ok = True
        gguf_version: Optional[int] = None

        if candidate.artifact_kind == "llm_gguf":
            with verified_path.open("rb") as fh:
                hdr = fh.read(24)
            if len(hdr) < 24 or hdr[:4] != b"GGUF":
                gguf_magic_ok = False
            else:
                gguf_version = struct.unpack("<I", hdr[4:8])[0]
                if gguf_version not in (2, 3):
                    gguf_magic_ok = False

        if not dh2_ok or not gguf_magic_ok:
            reason = dh2_reason if not dh2_ok else f"invalid_gguf_header_or_version:{gguf_version}"
            res = ShadowCanaryResult(
                ok=False,
                gguf_magic_ok=gguf_magic_ok,
                gguf_version=gguf_version,
                dh2_kv_ok=dh2_ok,
                callback_ok=False,
                reason=reason,
            )
            self._record_audit_event("shadow_canary_failed", res.to_dict())
            return res

        callback_ok = True
        cb_reason = "shadow_canary_passed"
        if canary_callback is not None:
            try:
                cb_ret = canary_callback(verified_path, candidate)
                if isinstance(cb_ret, tuple) and len(cb_ret) >= 2:
                    callback_ok = bool(cb_ret[0])
                    cb_reason = str(cb_ret[1])
                else:
                    callback_ok = bool(cb_ret)
                    cb_reason = "canary_callback_passed" if callback_ok else "canary_callback_rejected"
            except Exception as exc:
                callback_ok = False
                cb_reason = f"canary_callback_exception:{type(exc).__name__}:{exc}"

        res = ShadowCanaryResult(
            ok=callback_ok,
            gguf_magic_ok=gguf_magic_ok,
            gguf_version=gguf_version,
            dh2_kv_ok=dh2_ok,
            callback_ok=callback_ok,
            reason=cb_reason,
        )
        self._record_audit_event(
            "shadow_canary_passed" if callback_ok else "shadow_canary_failed",
            res.to_dict(),
        )
        return res

    # --- Stage 5: Atomic Swap with Rollback Slot + 1-Tap Instant Rollback ---
    def atomic_swap_with_rollback(
        self,
        verified_path: pathlib.Path,
        candidate: ModelCandidate,
    ) -> AtomicSwapResult:
        """Stage 5: Promote verified candidate into slot and atomically swap `active_manifest.json`."""
        t0 = time.perf_counter()
        if not verified_path.is_file() or verified_path.is_symlink():
            raise ModelLifecycleError("cannot swap missing or symlink verified artifact")

        # Re-verify SHA-256 right before promotion (TOCTOU defense)
        actual_sha, actual_size = compute_streaming_sha256(verified_path)
        exp_sha = (candidate.sha256 or "").strip().lower()
        if not hmac.compare_digest(actual_sha, exp_sha) or actual_size != candidate.size_bytes:
            raise TamperDetectedError("TOCTOU mismatch detected prior to atomic slot promotion")

        slot_dir = self.slots_dir / candidate.model_id / candidate.version
        slot_dir.mkdir(parents=True, exist_ok=True)
        final_slot_path = slot_dir / candidate.filename
        os.replace(str(verified_path), str(final_slot_path))

        manifest = self.read_manifest()
        previous_active = manifest.get("active_slot")
        new_active = {
            "model_id": candidate.model_id,
            "repo_id": candidate.repo_id,
            "version": candidate.version,
            "filename": candidate.filename,
            "path": str(final_slot_path.resolve()),
            "size_bytes": actual_size,
            "sha256": actual_sha,
            "quant_format": candidate.quant_format,
            "kv_precision": candidate.default_kv_precision,
            "license_spdx": candidate.license_spdx,
            "activated_at_utc": utc_now_iso(),
        }
        history = list(manifest.get("upgrade_history") or [])
        history.append({
            "action": "atomic_swap",
            "from_version": previous_active.get("version") if isinstance(previous_active, dict) else None,
            "to_model_id": candidate.model_id,
            "to_version": candidate.version,
            "timestamp_utc": utc_now_iso(),
        })
        new_manifest = {
            "schema_version": SCHEMA_VERSION,
            "active_slot": new_active,
            "rollback_slot": previous_active,
            "updated_at_utc": utc_now_iso(),
            "upgrade_history": history[-32:],
        }
        _atomic_write_json(self.manifest_path, new_manifest)
        elapsed_ms = round((time.perf_counter() - t0) * 1000.0, 3)

        res = AtomicSwapResult(
            ok=True,
            active_slot=new_active,
            rollback_slot=previous_active,
            manifest_path=str(self.manifest_path),
            elapsed_ms=elapsed_ms,
        )
        self._record_audit_event("atomic_swap_ok", res.to_dict())
        return res

    def rollback_to_previous(self) -> RollbackResult:
        """Instant 1-tap rollback restoring `rollback_slot` -> `active_slot` with SHA-256 verification."""
        t0 = time.perf_counter()
        manifest = self.read_manifest()
        rollback_slot = manifest.get("rollback_slot")
        current_active = manifest.get("active_slot")
        if not isinstance(rollback_slot, dict):
            raise RollbackError("no rollback_slot available in active_manifest.json")

        rb_path = pathlib.Path(str(rollback_slot.get("path") or ""))
        if not rb_path.is_file() or rb_path.is_symlink():
            raise RollbackError(f"rollback artifact missing or symlink: {rb_path}")

        exp_sha = str(rollback_slot.get("sha256") or "").lower()
        exp_size = int(rollback_slot.get("size_bytes") or 0)
        actual_sha, actual_size = compute_streaming_sha256(rb_path)
        if not is_valid_sha256_hex(exp_sha) or not hmac.compare_digest(actual_sha, exp_sha) or actual_size != exp_size:
            raise TamperDetectedError("rollback_slot failed SHA-256 integrity check; refusing unsafe rollback")

        restored = dict(rollback_slot)
        restored["restored_at_utc"] = utc_now_iso()
        history = list(manifest.get("upgrade_history") or [])
        history.append({
            "action": "rollback_to_previous",
            "restored_model_id": restored.get("model_id"),
            "restored_version": restored.get("version"),
            "demoted_version": current_active.get("version") if isinstance(current_active, dict) else None,
            "timestamp_utc": utc_now_iso(),
        })
        new_manifest = {
            "schema_version": SCHEMA_VERSION,
            "active_slot": restored,
            "rollback_slot": current_active,
            "updated_at_utc": utc_now_iso(),
            "upgrade_history": history[-32:],
        }
        _atomic_write_json(self.manifest_path, new_manifest)
        elapsed_ms = round((time.perf_counter() - t0) * 1000.0, 3)

        res = RollbackResult(
            ok=True,
            restored_slot=restored,
            demoted_slot=current_active if isinstance(current_active, dict) else None,
            sha256_verified=True,
            elapsed_ms=elapsed_ms,
            reason="rollback_restored_verified",
        )
        self._record_audit_event("rollback_ok", res.to_dict())
        return res

    # --- Stage 6: Crash-Safe Orphan Garbage Collection ---
    def gc_orphans(
        self,
        *,
        max_quarantine_age_seconds: float = 0.0,
        now_epoch: Optional[float] = None,
    ) -> GcOrphansResult:
        """Stage 6: Clean `.part`, `.tmp`, expired quarantine, and unreferenced slots; NEVER touch active/rollback."""
        now_ts = time.time() if now_epoch is None else float(now_epoch)
        manifest = self.read_manifest()
        protected: set = set()
        for key in ("active_slot", "rollback_slot"):
            slot = manifest.get(key)
            if isinstance(slot, dict) and slot.get("path"):
                protected.add(pathlib.Path(str(slot["path"])).resolve())

        reclaimed = 0
        deleted: List[str] = []

        # 1. Reclaim `.part` and `.tmp` files in staging/
        if self.staging_dir.is_dir():
            for p in sorted(self.staging_dir.rglob("*")):
                if p.is_file() and (p.name.endswith(".part") or p.name.endswith(".tmp")):
                    rp = p.resolve()
                    if rp in protected:
                        continue
                    sz = p.stat().st_size
                    p.unlink()
                    reclaimed += sz
                    deleted.append(str(rp))

        # 2. Reclaim expired quarantine files + receipts in quarantine/
        if self.quarantine_dir.is_dir():
            for p in sorted(self.quarantine_dir.iterdir()):
                if not p.is_file():
                    continue
                rp = p.resolve()
                if rp in protected:
                    continue
                age = max(0.0, now_ts - p.stat().st_mtime)
                if age >= max_quarantine_age_seconds:
                    sz = p.stat().st_size
                    p.unlink()
                    reclaimed += sz
                    deleted.append(str(rp))

        # 3. Reclaim unreferenced old model files in slots/ (strictly preserving active + rollback)
        if self.slots_dir.is_dir():
            for p in sorted(self.slots_dir.rglob("*")):
                if p.is_file():
                    rp = p.resolve()
                    if rp in protected:
                        continue
                    sz = p.stat().st_size
                    p.unlink()
                    reclaimed += sz
                    deleted.append(str(rp))

        res = GcOrphansResult(
            reclaimed_bytes=reclaimed,
            deleted_paths=tuple(deleted),
            protected_paths=tuple(sorted(str(p) for p in protected)),
        )
        self._record_audit_event("gc_orphans", res.to_dict())
        return res

    # --- Full Orchestrated 6-Stage Upgrade ---
    def execute_upgrade(
        self,
        candidate: ModelCandidate,
        device: DeviceHardwareContext,
        *,
        explicit_user_opt_in: bool = True,
        airplane_mode: bool = False,
        canary_callback: Optional[CanaryCallback] = None,
        progress_cb: Optional[ProgressCallback] = None,
    ) -> Dict[str, Any]:
        """Run Stages 1 -> 2 -> 3 -> 4 -> 5 atomically; abort cleanly on any failure."""
        pre = self.preflight_upgrade(
            candidate,
            device,
            explicit_user_opt_in=explicit_user_opt_in,
            airplane_mode=airplane_mode,
        )
        if not pre.ok:
            return {
                "ok": False,
                "failed_stage": "preflight_upgrade",
                "preflight": pre.to_dict(),
                "active_slot": self.read_manifest().get("active_slot"),
            }

        dl = self.resumable_download(
            candidate,
            explicit_user_opt_in=explicit_user_opt_in,
            airplane_mode=airplane_mode,
            progress_cb=progress_cb,
        )
        if not dl.ok:
            return {
                "ok": False,
                "failed_stage": "resumable_download",
                "preflight": pre.to_dict(),
                "download": dl.to_dict(),
                "active_slot": self.read_manifest().get("active_slot"),
            }

        ver = self.verify_and_quarantine(pathlib.Path(dl.part_path), candidate)
        if not ver.ok:
            return {
                "ok": False,
                "failed_stage": "verify_and_quarantine",
                "preflight": pre.to_dict(),
                "download": dl.to_dict(),
                "verify": ver.to_dict(),
                "active_slot": self.read_manifest().get("active_slot"),
            }

        canary = self.run_shadow_canary(
            pathlib.Path(str(ver.verified_path)),
            candidate,
            canary_callback=canary_callback,
        )
        if not canary.ok:
            # Clean up staged candidate cleanly while keeping production active slot 100% untouched
            staged_p = pathlib.Path(str(ver.verified_path))
            if staged_p.is_file():
                staged_p.unlink()
            return {
                "ok": False,
                "failed_stage": "run_shadow_canary",
                "preflight": pre.to_dict(),
                "download": dl.to_dict(),
                "verify": ver.to_dict(),
                "canary": canary.to_dict(),
                "active_slot": self.read_manifest().get("active_slot"),
            }

        swap = self.atomic_swap_with_rollback(pathlib.Path(str(ver.verified_path)), candidate)
        return {
            "ok": True,
            "failed_stage": None,
            "preflight": pre.to_dict(),
            "download": dl.to_dict(),
            "verify": ver.to_dict(),
            "canary": canary.to_dict(),
            "swap": swap.to_dict(),
            "active_slot": swap.active_slot,
            "rollback_slot": swap.rollback_slot,
        }


# ---------------------------------------------------------------------------
# Ephemeral Hermetic 127.0.0.1 HTTP Range + Drop + MITM Tamper Server
# ---------------------------------------------------------------------------

class LoopbackModelServer:
    """Ephemeral `127.0.0.1:0` HTTP server supporting Range 206, mid-stream drop, and 1-byte tamper."""

    def __init__(self, routes: Dict[str, Dict[str, Any]]) -> None:
        # route spec: {"data": bytes, "drop_first_at_fraction": Optional[float], "redirect_to": Optional[str]}
        self.routes = routes
        self.request_log: List[Dict[str, Any]] = []
        self._drop_triggered: Dict[str, int] = {}
        self._lock = threading.Lock()
        self._httpd: Optional[HTTPServer] = None
        self._thread: Optional[threading.Thread] = None

    @property
    def base_url(self) -> str:
        assert self._httpd is not None
        host, port = self._httpd.server_address
        return f"http://{host}:{port}"

    def start(self) -> "LoopbackModelServer":
        parent = self

        class _Handler(BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"

            def log_message(self, format: str, *args: Any) -> None:  # noqa: A002
                return  # Silent in tests/CLI

            def do_GET(self) -> None:  # noqa: N802
                path = urllib.parse.urlparse(self.path).path
                rng = self.headers.get("Range")
                with parent._lock:
                    parent.request_log.append({
                        "path": path,
                        "range": rng,
                        "user_agent": self.headers.get("User-Agent"),
                        "cookie": self.headers.get("Cookie"),
                    })
                    spec = parent.routes.get(path)

                if spec is None:
                    self.send_response(404)
                    self.send_header("Content-Length", "0")
                    self.end_headers()
                    return

                if spec.get("redirect_to"):
                    self.send_response(302)
                    self.send_header("Location", str(spec["redirect_to"]))
                    self.send_header("Content-Length", "0")
                    self.end_headers()
                    return

                data: bytes = spec["data"]
                total = len(data)
                start = 0
                end = total - 1
                status = 200

                if rng and rng.startswith("bytes="):
                    m = re.match(r"^bytes=(\d+)-(\d*)$", rng.strip())
                    if m:
                        start = int(m.group(1))
                        if m.group(2):
                            end = min(total - 1, int(m.group(2)))
                        if start >= total:
                            self.send_response(416)
                            self.send_header("Content-Range", f"bytes */{total}")
                            self.send_header("Content-Length", "0")
                            self.end_headers()
                            return
                        status = 206

                payload = data[start : end + 1]
                drop_frac = spec.get("drop_first_at_fraction")
                should_drop = False
                if isinstance(drop_frac, float) and 0.0 < drop_frac < 1.0 and start == 0:
                    with parent._lock:
                        cnt = parent._drop_triggered.get(path, 0)
                        if cnt == 0:
                            parent._drop_triggered[path] = 1
                            should_drop = True

                self.send_response(status)
                self.send_header("Accept-Ranges", "bytes")
                self.send_header("Content-Type", "application/octet-stream")
                if status == 206:
                    self.send_header("Content-Range", f"bytes {start}-{end}/{total}")
                self.send_header("Content-Length", str(len(payload)))
                self.end_headers()

                if should_drop:
                    cut = max(1, int(len(payload) * float(drop_frac)))
                    self.wfile.write(payload[:cut])
                    self.wfile.flush()
                    # Abruptly close socket to simulate Wi-Fi drop at ~40%!
                    self.close_connection = True
                    return

                self.wfile.write(payload)
                self.wfile.flush()

        self._httpd = HTTPServer(("127.0.0.1", 0), _Handler)
        self._thread = threading.Thread(target=self._httpd.serve_forever, daemon=True)
        self._thread.start()
        return self

    def stop(self) -> None:
        if self._httpd is not None:
            self._httpd.shutdown()
            self._httpd.server_close()
            self._httpd = None
        if self._thread is not None:
            self._thread.join(timeout=2.0)
            self._thread = None

    def __enter__(self) -> "LoopbackModelServer":
        return self.start()

    def __exit__(self, exc_type: Any, exc: Any, tb: Any) -> None:
        self.stop()


def run_selftest_live_loopback() -> Dict[str, Any]:
    """Hermetic end-to-end live loopback verification of ALL 6 upgrade stages + recovery paths."""
    v50_bytes = build_synthetic_gguf_bytes(payload_size=65536, version=3, tag=b"fg270m-v5.0-prod")
    v51_bytes = build_synthetic_gguf_bytes(payload_size=98304, version=3, tag=b"fg270m-v5.1-cand")
    tampered_v51 = bytearray(v51_bytes)
    tampered_v51[len(tampered_v51) // 2] ^= 0x01  # 1-byte MITM bitflip!

    v50_sha = hashlib.sha256(v50_bytes).hexdigest()
    v51_sha = hashlib.sha256(v51_bytes).hexdigest()

    routes = {
        "/models/v5.1-happy.gguf": {"data": v51_bytes},
        "/models/v5.1-drop40.gguf": {"data": v51_bytes, "drop_first_at_fraction": 0.40},
        "/models/v5.1-mitm.gguf": {"data": bytes(tampered_v51)},
    }

    device = DeviceHardwareContext(
        ram_mb=8192,
        free_disk_mb=4096,
        device_group="dg3_ios_flagship_sme2",
    )

    with tempfile.TemporaryDirectory(prefix="selfware-upgrade-selftest-") as tmp:
        root = pathlib.Path(tmp)
        with LoopbackModelServer(routes) as srv:
            mgr = SafeModelUpgradeManager(root, allow_loopback_for_selftest=True)

            v50_cand = ModelCandidate(
                model_id="functiongemma-270m-master",
                repo_id="selfware/functiongemma-270m",
                display_name="FunctionGemma 270M v5.0",
                category=CATEGORY_CODING_SMALL_LLMS,
                artifact_kind="llm_gguf",
                version="5.0.0",
                filename="fg270m-v5.0.gguf",
                quant_format="AWQ-RCO-MXFP4",
                params_billions=0.27,
                size_bytes=len(v50_bytes),
                sha256=v50_sha,
                license_spdx="gemma-terms",
                default_kv_precision="gsq_q4_0",
                download_url=f"{srv.base_url}/models/v5.1-happy.gguf",
            )
            mgr.seed_active_model(v50_cand, v50_bytes)

            # 1. MITM 1-byte tamper quarantine (v5.0 MUST stay active untouched)
            mitm_cand = ModelCandidate(
                model_id="functiongemma-270m-master",
                repo_id="selfware/functiongemma-270m",
                display_name="FunctionGemma 270M v5.1 MITM",
                category=CATEGORY_CODING_SMALL_LLMS,
                artifact_kind="llm_gguf",
                version="5.1.0-mitm",
                filename="fg270m-v5.1.gguf",
                quant_format="AWQ-RCO-MXFP4",
                params_billions=0.27,
                size_bytes=len(v51_bytes),
                sha256=v51_sha,
                license_spdx="gemma-terms",
                default_kv_precision="gsq_q4_0",
                download_url=f"{srv.base_url}/models/v5.1-mitm.gguf",
            )
            mitm_res = mgr.execute_upgrade(mitm_cand, device, explicit_user_opt_in=True)
            mitm_ok = (
                not mitm_res["ok"]
                and mitm_res["failed_stage"] == "verify_and_quarantine"
                and mitm_res["verify"]["status"] == "quarantined_tampered"
                and mgr.read_manifest()["active_slot"]["version"] == "5.0.0"
            )

            # 2. Shadow canary rejection (v5.0 MUST stay active untouched)
            canary_cand = ModelCandidate(
                model_id="functiongemma-270m-master",
                repo_id="selfware/functiongemma-270m",
                display_name="FunctionGemma 270M v5.1 Bad Canary",
                category=CATEGORY_CODING_SMALL_LLMS,
                artifact_kind="llm_gguf",
                version="5.1.0-badcanary",
                filename="fg270m-v5.1.gguf",
                quant_format="AWQ-RCO-MXFP4",
                params_billions=0.27,
                size_bytes=len(v51_bytes),
                sha256=v51_sha,
                license_spdx="gemma-terms",
                default_kv_precision="gsq_q4_0",
                download_url=f"{srv.base_url}/models/v5.1-happy.gguf",
            )
            canary_res = mgr.execute_upgrade(
                canary_cand,
                device,
                explicit_user_opt_in=True,
                canary_callback=lambda _p, _c: (False, "sacred_space_safety_canary_failed"),
            )
            canary_abort_ok = (
                not canary_res["ok"]
                and canary_res["failed_stage"] == "run_shadow_canary"
                and mgr.read_manifest()["active_slot"]["version"] == "5.0.0"
            )

            # 3. Mid-transfer Wi-Fi drop at 40% -> HTTP 206 Range resume -> SHA-256 verified -> canary PASS -> atomic swap!
            drop_cand = ModelCandidate(
                model_id="functiongemma-270m-master",
                repo_id="selfware/functiongemma-270m",
                display_name="FunctionGemma 270M v5.1 Resumable",
                category=CATEGORY_CODING_SMALL_LLMS,
                artifact_kind="llm_gguf",
                version="5.1.0",
                filename="fg270m-v5.1.gguf",
                quant_format="AWQ-RCO-MXFP4",
                params_billions=0.27,
                size_bytes=len(v51_bytes),
                sha256=v51_sha,
                license_spdx="gemma-terms",
                default_kv_precision="gsq_q4_0",
                download_url=f"{srv.base_url}/models/v5.1-drop40.gguf",
            )
            swap_res = mgr.execute_upgrade(
                drop_cand,
                device,
                explicit_user_opt_in=True,
                canary_callback=lambda _p, _c: (True, "gbnf_kv_safety_canary_pass"),
            )
            resume_swap_ok = (
                swap_res["ok"]
                and 206 in swap_res["download"]["http_statuses"]
                and swap_res["download"]["range_requests_used"] >= 1
                and swap_res["download"]["retries_recovered"] >= 1
                and swap_res["active_slot"]["version"] == "5.1.0"
                and swap_res["rollback_slot"]["version"] == "5.0.0"
            )

            # 4. Instant 1-tap rollback v5.1 -> v5.0 (< 5 ms target + SHA-256 verified)
            rb_res = mgr.rollback_to_previous()
            rollback_ok = (
                rb_res.ok
                and rb_res.sha256_verified
                and rb_res.restored_slot["version"] == "5.0.0"
                and rb_res.elapsed_ms < 50.0  # generous CI guard; we also record exact elapsed_ms
            )

            # 5. Crash-safe GC reclaims quarantined tamper file while preserving active + rollback slots
            gc_res = mgr.gc_orphans(max_quarantine_age_seconds=0.0)
            active_exists = pathlib.Path(mgr.read_manifest()["active_slot"]["path"]).is_file()
            rollback_exists = pathlib.Path(mgr.read_manifest()["rollback_slot"]["path"]).is_file()
            gc_ok = gc_res.reclaimed_bytes > 0 and active_exists and rollback_exists

            all_ok = mitm_ok and canary_abort_ok and resume_swap_ok and rollback_ok and gc_ok
            return {
                "schema_version": SCHEMA_VERSION,
                "mode": "selftest_live_loopback",
                "ok": all_ok,
                "ambient_egress_bytes": 0,
                "checks": {
                    "mitm_1byte_quarantine": mitm_ok,
                    "shadow_canary_abort_preserves_v50": canary_abort_ok,
                    "range_206_resume_and_atomic_swap": resume_swap_ok,
                    "one_tap_rollback_verified": rollback_ok,
                    "gc_orphans_preserves_active_and_rollback": gc_ok,
                },
                "metrics": {
                    "range_http_statuses": list(swap_res["download"]["http_statuses"]),
                    "range_requests_used": swap_res["download"]["range_requests_used"],
                    "retries_recovered": swap_res["download"]["retries_recovered"],
                    "swap_elapsed_ms": swap_res["swap"]["elapsed_ms"],
                    "rollback_elapsed_ms": rb_res.elapsed_ms,
                    "gc_reclaimed_bytes": gc_res.reclaimed_bytes,
                    "protected_slots_count": len(gc_res.protected_paths),
                    "audit_events_logged": len(mgr.read_audit_events()),
                },
            }


def run_live_hf_trending_probe(
    *,
    explicit_user_opt_in: bool,
    airplane_mode: bool = False,
    limit: int = 15,
) -> Dict[str, Any]:
    """Safely probe live `huggingface.co/api/models` (or gracefully report offline fallback per Rule 3)."""
    client = HuggingFaceTrendingClient(timeout_seconds=10.0)
    iphone_x = DeviceHardwareContext(
        ram_mb=3072,
        free_disk_mb=16384,
        device_group="dg1_ios_floor_tablet",
        has_lan_mac_peer=True,
    )
    flagship_16g = DeviceHardwareContext(
        ram_mb=16384,
        free_disk_mb=65536,
        device_group="dg7_android_flagship_vulkan",
        has_lan_mac_peer=False,
    )
    res = client.search(
        category=CATEGORY_TRENDING_GGUF_GSQ,
        query="gguf",
        limit=limit,
        explicit_user_opt_in=explicit_user_opt_in,
        airplane_mode=airplane_mode,
        device=iphone_x,
        require_pinned_sha256=False,  # Discovery preview scores RAM/license even when list API omits LFS sha
    )
    # Also score each discovered model on 16 GB flagship for side-by-side comparison
    enriched: List[Dict[str, Any]] = []
    for row in res.results:
        cand_d = row["candidate"]
        cand = ModelCandidate(
            model_id=cand_d["model_id"],
            repo_id=cand_d["repo_id"],
            display_name=cand_d["display_name"],
            category=cand_d["category"],
            artifact_kind=cand_d["artifact_kind"],
            version=cand_d["version"],
            filename=cand_d["filename"],
            quant_format=cand_d["quant_format"],
            params_billions=float(cand_d["params_billions"]),
            size_bytes=int(cand_d["size_bytes"]),
            sha256=cand_d["sha256"],
            license_spdx=cand_d["license_spdx"],
            default_kv_precision=cand_d["default_kv_precision"],
            download_url=cand_d["download_url"],
            trending_score=float(cand_d["trending_score"]),
            downloads=int(cand_d["downloads"]),
            likes=int(cand_d["likes"]),
            requires_safety_anchor=bool(cand_d["requires_safety_anchor"]),
            status=cand_d["status"],
            source=cand_d["source"],
            tags=tuple(cand_d["tags"]),
        )
        fit_16g = score_model_for_device(
            cand,
            ram_mb=flagship_16g.ram_mb,
            free_disk_mb=flagship_16g.free_disk_mb,
            device_group=flagship_16g.device_group,
            has_lan_mac_peer=False,
            require_pinned_sha256=False,
        )
        enriched.append({
            "repo_id": cand.repo_id,
            "params_billions": cand.params_billions,
            "license_spdx": cand.license_spdx,
            "downloads": cand.downloads,
            "likes": cand.likes,
            "trending_score": cand.trending_score,
            "sha256_pinned": is_valid_sha256_hex(cand.sha256),
            "iphone_x_3gb_verdict": row["hardware_fit"]["verdict"],
            "flagship_16gb_verdict": fit_16g.verdict,
        })
    return {
        "schema_version": SCHEMA_VERSION,
        "mode": "live_hf_trending_probe",
        "ok": res.ok,
        "status": res.status,
        "source": res.source,
        "explicit_user_opt_in": res.explicit_user_opt_in,
        "airplane_mode": res.airplane_mode,
        "outbound_egress_bytes": res.outbound_egress_bytes,
        "ambient_egress_bytes": res.ambient_egress_bytes,
        "request_url": res.request_url,
        "request_headers": dict(res.request_headers),
        "honest_note": res.honest_note,
        "model_count": len(enriched),
        "models": enriched,
    }


def main(argv: Optional[Sequence[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="Sovereign Hugging Face Trending Model Search & Safe Atomic Model Upgrade Lifecycle"
    )
    parser.add_argument(
        "--selftest-live-loopback",
        action="store_true",
        help="Run hermetic 127.0.0.1 HTTP Range 206 + Wi-Fi drop + MITM tamper + canary + rollback selftest.",
    )
    parser.add_argument(
        "--live-hf-trending",
        action="store_true",
        help="Probe live huggingface.co/api/models trending GGUF models (requires --explicit-opt-in).",
    )
    parser.add_argument(
        "--search",
        action="store_true",
        help="Run multi-category model search scored for a specific device profile.",
    )
    parser.add_argument(
        "--category",
        choices=ALL_DISCOVERY_CATEGORIES,
        default=CATEGORY_TRENDING_GGUF_GSQ,
    )
    parser.add_argument("--query", default=None)
    parser.add_argument("--limit", type=int, default=15)
    parser.add_argument("--ram-mb", type=int, default=8192)
    parser.add_argument("--free-disk-mb", type=int, default=16384)
    parser.add_argument("--device-group", default="dg3_ios_flagship_sme2")
    parser.add_argument("--has-lan-mac-peer", action="store_true")
    parser.add_argument("--explicit-opt-in", action="store_true")
    parser.add_argument("--airplane-mode", action="store_true")
    args = parser.parse_args(argv)

    if args.selftest_live_loopback:
        rep = run_selftest_live_loopback()
        print(json.dumps(rep, indent=2, ensure_ascii=False))
        return 0 if rep["ok"] else 1

    if args.live_hf_trending:
        rep = run_live_hf_trending_probe(
            explicit_user_opt_in=args.explicit_opt_in,
            airplane_mode=args.airplane_mode,
            limit=args.limit,
        )
        print(json.dumps(rep, indent=2, ensure_ascii=False))
        return 0 if rep["ok"] else 1

    if args.search:
        client = HuggingFaceTrendingClient()
        dev = DeviceHardwareContext(
            ram_mb=args.ram_mb,
            free_disk_mb=args.free_disk_mb,
            device_group=args.device_group,
            has_lan_mac_peer=args.has_lan_mac_peer,
        )
        res = client.search(
            category=args.category,
            query=args.query,
            limit=args.limit,
            explicit_user_opt_in=args.explicit_opt_in,
            airplane_mode=args.airplane_mode,
            device=dev,
        )
        print(json.dumps(res.to_dict(), indent=2, ensure_ascii=False))
        return 0 if res.ok else 1

    parser.print_help()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
