#!/usr/bin/env python3
"""BrowserStack Real-Device Qwen4-35B-A3B-IQ2_S MoE Expert Offload/Onload Benchmarker.

Measures real physical flash random expert page-in throughput (FileChannel / F_NOCACHE
pread + POSIX mmap/madvise), Zipfian (s=1.15) 25% & 50% expert LRU cache hit rates,
on-device CPU IQ2_S 2-bit unpack+dot throughput, SSD --ple 6 KiB n-gram random lookup
latency, OS memory/JetSam/LMK ceilings, free flash capacity, and strict 0 B cloud egress
across diverse real physical Android & Apple devices on BrowserStack App Automate.

100% Python 3.9+ standard-library only (bare `--without-pip` venv compatible).
Strict credential hygiene: reads credentials purely in-memory and redacts every output.
Strict concurrency safety: enforces `batch_size <= 2` simultaneous sessions.
"""

from __future__ import annotations

import argparse
import base64
from dataclasses import dataclass
import datetime as dt
import hashlib
import json
import math
import os
import pathlib
import re
import struct
import subprocess
import time
import urllib.error
import urllib.parse
import urllib.request
import zlib
from typing import Any, Callable, Dict, Iterable, List, Mapping, Optional, Sequence, Set, Tuple

SCHEMA_VERSION = "selfware-bs-qwen4-moe-offload/1.0"
SUITE_NAME = "browserstack_qwen4_moe_offload"
MODEL_TARGET = "Qwen4-35B-A3B-GSQ-RCO-IQ2_S"
RECEIPT_MARKER = "SELFWARE_QWEN4_MOE_OFFLOAD_RECEIPT:"

ESPRESSO_API = "https://api-cloud.browserstack.com/app-automate/espresso/v2"
XCUITEST_API = "https://api-cloud.browserstack.com/app-automate/xcuitest/v2"
DEVICES_URL = "https://api-cloud.browserstack.com/app-automate/devices.json"

MAX_CONCURRENT_SESSIONS = 2
MIN_ANDROID_OS_MAJOR = 10
MIN_IOS_OS_MAJOR = 17
QWEN4_MIN_RAM_GIB = 10.0
QWEN4_MIN_FLASH_GIB = 36.0
QWEN4_WEIGHTS_GIB = 12.47
QWEN4_PLE_NGRAM_GIB = 20.27

VALID_VERDICTS = (
    "LOCAL_MMAP_EXPERT_LRU_ELIGIBLE",
    "LOCAL_STORAGE_BLOCKED_NEEDS_36GB_FLASH",
    "PAIRED_LAN_REQUIRED",
)

DEFAULT_MCP_CONFIG_PATH = pathlib.Path("/Users/ivo/.gemini/config/mcp_config.json")
DEFAULT_ANDROID_APK = pathlib.Path(
    "/Users/ivo/.cache/selfware-work/release-v0915-mobile/mobile/android/"
    "SelfwareSubstrate/app/build/outputs/apk/debug/app-debug.apk"
)
DEFAULT_ANDROID_TEST_APK = pathlib.Path(
    "/Users/ivo/.cache/selfware-work/release-v0915-mobile/mobile/android/"
    "SelfwareSubstrate/app/build/outputs/apk/androidTest/debug/app-debug-androidTest.apk"
)
DEFAULT_IOS_IPA = pathlib.Path("/tmp/sw-qwen4-ios-dd/pkg/SelfwareSubstrate-ios-arm64.ipa")
DEFAULT_IOS_RUNNER_ZIP = pathlib.Path(
    "/tmp/sw-qwen4-ios-dd/pkg/SelfwareSubstrateRealDeviceUITests-Runner.zip"
)
DEFAULT_OUTPUT_DIR = pathlib.Path(
    "/Users/ivo/.gemini/antigravity-cli/brain/90e50ec0-cd2a-463e-95e5-3560cbc1c639/"
    "browserstack_qwen4_moe_offload"
)

ANDROID_TEST_CLASSES: Tuple[str, ...] = (
    "design.selfware.substrate.Qwen4MoEExpertOffloadBenchmarkTest",
)
IOS_ONLY_TESTING: Tuple[str, ...] = (
    "SelfwareSubstrateRealDeviceUITests/Qwen4MoEExpertOffloadRealDeviceUITests/"
    "testQwen4MoEExpertOffloadOnRealAppleHardware",
)


@dataclass(frozen=True)
class DeviceSlot:
    slot_id: str
    platform: str
    silicon_vendor: str
    silicon_tier: str
    form_factor: str
    preferred: str
    fallbacks: Tuple[str, ...] = ()
    min_os_major: int = 10


TARGET_DEVICE_SLOTS: Tuple[DeviceSlot, ...] = (
    DeviceSlot(
        slot_id="android_pixel_10_pro_16gb",
        platform="android",
        silicon_vendor="Google",
        silicon_tier="Google Tensor G5 (16 GB)",
        form_factor="phone",
        preferred="Google Pixel 10 Pro-16.0",
        fallbacks=("Google Pixel 9 Pro-15.0", "Google Pixel 10-16.0", "Google Pixel 11 Pro-17.0"),
        min_os_major=14,
    ),
    DeviceSlot(
        slot_id="android_s25_ultra_12gb",
        platform="android",
        silicon_vendor="Qualcomm",
        silicon_tier="Snapdragon 8 Elite (12 GB)",
        form_factor="phone",
        preferred="Samsung Galaxy S25 Ultra-15.0",
        fallbacks=("Samsung Galaxy S26 Ultra-16.0", "OnePlus 13R-15.0", "Samsung Galaxy S24 Ultra-14.0"),
        min_os_major=14,
    ),
    DeviceSlot(
        slot_id="android_tab_s10_plus_12gb",
        platform="android",
        silicon_vendor="MediaTek",
        silicon_tier="Dimensity 9300+ Tablet (12 GB)",
        form_factor="tablet",
        preferred="Samsung Galaxy Tab S10 Plus-15.0",
        fallbacks=("Samsung Galaxy Tab S11-16.0", "Samsung Galaxy Tab S12 Plus-17.0", "Samsung Galaxy Tab S9-13.0"),
        min_os_major=12,
    ),
    DeviceSlot(
        slot_id="android_moto_g71_6gb",
        platform="android",
        silicon_vendor="Qualcomm",
        silicon_tier="Snapdragon 695 Mid-Tier (6 GB)",
        form_factor="phone",
        preferred="Motorola Moto G71 5G-11.0",
        fallbacks=("Samsung Galaxy S23-13.0", "OnePlus 12R-14.0", "Samsung Galaxy M32-11.0"),
        min_os_major=10,
    ),
    DeviceSlot(
        slot_id="ios_iphone_16_pro_max_a18p",
        platform="ios",
        silicon_vendor="Apple",
        silicon_tier="Apple A18 Pro (8 GB)",
        form_factor="phone",
        preferred="iPhone 16 Pro Max-18",
        fallbacks=("iPhone 16 Pro-18", "iPhone 17 Pro Max-26"),
        min_os_major=17,
    ),
    DeviceSlot(
        slot_id="ios_ipad_air_13_2025_m3",
        platform="ios",
        silicon_vendor="Apple",
        silicon_tier="Apple M3 iPad (8 GB)",
        form_factor="tablet",
        preferred="iPad Air 13 2025-18",
        fallbacks=("iPad Pro 13 2024-17", "iPad Pro 13 2025-26"),
        min_os_major=17,
    ),
    DeviceSlot(
        slot_id="ios_iphone_16e_a18",
        platform="ios",
        silicon_vendor="Apple",
        silicon_tier="Apple A18 (8 GB)",
        form_factor="phone",
        preferred="iPhone 16e-18",
        fallbacks=("iPhone 16-18", "iPhone 16 Plus-18"),
        min_os_major=17,
    ),
    DeviceSlot(
        slot_id="ios_iphone_15_a16",
        platform="ios",
        silicon_vendor="Apple",
        silicon_tier="Apple A16 Bionic (6 GB)",
        form_factor="phone",
        preferred="iPhone 15-17",
        fallbacks=("iPhone 15 Plus-17", "iPhone 15-26"),
        min_os_major=17,
    ),
)

OS_VERSION_RE = re.compile(r"^\s*(\d+)(?:\.(\d+))?(?:\.(\d+))?(.*)$")
DEVICE_OS_SUFFIX_RE = re.compile(r"^(.*)-(\d+(?:\.\d+)*(?:\s+[A-Za-z0-9._-]+)?)\s*$")
TRAFFICSTATS_RE = re.compile(r"TrafficStats\s+UID\s+TX\s+delta=(\d+)\s*B")


def load_browserstack_credentials(
    mcp_config_path: Optional[pathlib.Path] = DEFAULT_MCP_CONFIG_PATH,
    *,
    allow_mcp_fallback: bool = True,
) -> Tuple[str, str]:
    """Load BrowserStack credentials purely in-memory from env or mcp_config.json."""
    user = (
        os.environ.get("BROWSERSTACK_USERNAME", "").strip()
        or os.environ.get("BS_USER", "").strip()
    )
    key = (
        os.environ.get("BROWSERSTACK_ACCESS_KEY", "").strip()
        or os.environ.get("BS_KEY", "").strip()
    )
    if user and key:
        return user, key

    if allow_mcp_fallback and mcp_config_path is not None and mcp_config_path.is_file():
        cfg = json.loads(mcp_config_path.read_text(encoding="utf-8"))
        bs_env = ((cfg.get("mcpServers") or {}).get("browserstack") or {}).get("env") or {}
        user = str(bs_env.get("BROWSERSTACK_USERNAME") or "").strip()
        key = str(bs_env.get("BROWSERSTACK_ACCESS_KEY") or "").strip()
        if user and key:
            return user, key

    raise RuntimeError(
        "BrowserStack credentials unavailable. Export BROWSERSTACK_USERNAME and "
        "BROWSERSTACK_ACCESS_KEY or provide mcp_config.json with mcpServers.browserstack.env."
    )


def sanitize_text(text: str, user: str = "", key: str = "") -> str:
    """Redact credentials, Basic/Bearer auth headers, and signed URL tokens."""
    if not text:
        return text
    out = text
    if key:
        out = out.replace(key, "[REDACTED_KEY]")
        out = out.replace(urllib.parse.quote(key, safe=""), "[REDACTED_KEY]")
    if user:
        out = out.replace(user, "[REDACTED_USER]")
    if user and key:
        b64 = base64.b64encode(f"{user}:{key}".encode("utf-8")).decode("ascii")
        out = out.replace(b64, "[REDACTED_B64]")
    out = re.sub(r"(https?://)([^/@\s]+):([^/@\s]+)@", r"\1[REDACTED]@", out)
    out = re.sub(
        r"(Authorization\s*:\s*(?:Basic|Bearer)\s+)[A-Za-z0-9+/=._-]+",
        r"\1[REDACTED_AUTH]",
        out,
        flags=re.IGNORECASE,
    )
    out = re.sub(
        r"((?:auth_token|token|Signature|X-Amz-Signature|X-Amz-Credential|"
        r"AWSAccessKeyId|Expires|X-Amz-Security-Token|access_key)=)[^&\s\"'<>]+",
        r"\1[REDACTED]",
        out,
        flags=re.IGNORECASE,
    )
    return out


def slugify(name: str) -> str:
    return re.sub(r"[^a-z0-9]+", "_", name.lower()).strip("_")


def normalize_device_key(value: str) -> str:
    return re.sub(r"\s+", " ", value.strip().lower())


def split_device_string(device_key: str) -> Tuple[str, str]:
    raw = device_key.strip()
    m = DEVICE_OS_SUFFIX_RE.match(raw)
    if m:
        return m.group(1).strip(), m.group(2).strip()
    return raw, ""


def parse_os_major_and_beta(raw_version: str) -> Tuple[int, bool]:
    s = str(raw_version or "").strip()
    m = OS_VERSION_RE.match(s)
    if not m:
        return 0, ("beta" in s.lower() or "preview" in s.lower())
    major = int(m.group(1))
    tail = (m.group(4) or "").lower()
    is_beta = any(tok in tail for tok in ("beta", "preview", "rc", "alpha", "dev"))
    return major, is_beta


@dataclass(frozen=True)
class CatalogDevice:
    device_key: str
    device: str
    os_version: str
    os_major: int
    is_beta: bool
    platform: str
    form_factor: str


def _classify_form_factor(device_name: str) -> str:
    low = device_name.lower()
    if any(tok in low for tok in ("ipad", "tab ", "tab-", "tablet", " pad")):
        return "tablet"
    if any(tok in low for tok in ("fold", "flip", "razr")):
        return "foldable"
    return "phone"


def parse_devices_catalog(payload: Any) -> List[CatalogDevice]:
    """Parse BrowserStack `/app-automate/devices.json` into deduplicated real devices."""
    raw_items: List[Any] = (
        payload
        if isinstance(payload, list)
        else (
            payload.get("devices")
            if isinstance(payload, dict) and isinstance(payload.get("devices"), list)
            else []
        )
    )
    seen: Set[str] = set()
    out: List[CatalogDevice] = []
    for item in raw_items:
        if isinstance(item, dict):
            if item.get("realMobile") is False:
                continue
            raw_os = str(item.get("os") or item.get("platform") or "").strip().lower()
            dev = str(item.get("device") or item.get("name") or "").strip()
            osv = str(item.get("os_version") or item.get("osVersion") or "").strip()
            if not dev:
                continue
            if not osv:
                dev, osv = split_device_string(dev)
            if not osv:
                continue
            plat = (
                "ios"
                if raw_os in ("ios", "ipados") or "iphone" in dev.lower() or "ipad" in dev.lower()
                else "android"
            )
        elif isinstance(item, str):
            dev, osv = split_device_string(item)
            if not osv:
                continue
            plat = "ios" if ("iphone" in dev.lower() or "ipad" in dev.lower()) else "android"
        else:
            continue
        key = f"{dev}-{osv}"
        norm = f"{plat}:{normalize_device_key(key)}"
        if norm in seen:
            continue
        seen.add(norm)
        os_major, is_beta = parse_os_major_and_beta(osv)
        out.append(
            CatalogDevice(
                device_key=key,
                device=dev,
                os_version=osv,
                os_major=os_major,
                is_beta=is_beta,
                platform=plat,
                form_factor=_classify_form_factor(dev),
            )
        )
    out.sort(key=lambda d: (1 if d.is_beta else 0, -d.os_major, d.device.lower()))
    return out


def fetch_live_device_catalog(
    user: str,
    key: str,
    *,
    http_get: Optional[Callable[[str, Dict[str, str], int], Tuple[int, str]]] = None,
    timeout_sec: int = 30,
) -> Tuple[List[CatalogDevice], str]:
    """Query live BrowserStack `/app-automate/devices.json` catalog."""
    token = base64.b64encode(f"{user}:{key}".encode("utf-8")).decode("ascii")
    headers = {
        "Authorization": f"Basic {token}",
        "Accept": "application/json",
        "User-Agent": "selfware-qwen4-moe-offload-bench/1.0",
    }

    def _default_get(url: str, hdrs: Dict[str, str], timeout: int) -> Tuple[int, str]:
        req = urllib.request.Request(url, headers=hdrs, method="GET")
        try:
            with urllib.request.urlopen(req, timeout=timeout) as resp:
                return int(getattr(resp, "status", 200)), resp.read().decode("utf-8")
        except urllib.error.HTTPError as exc:
            body = exc.read().decode("utf-8", errors="replace") if exc.fp else ""
            return int(exc.code), body
        except urllib.error.URLError as exc:
            raise RuntimeError(
                f"Network error querying {sanitize_text(url, user, key)}: "
                f"{sanitize_text(str(exc), user, key)}"
            ) from None

    getter = http_get or _default_get
    code, body = getter(DEVICES_URL, headers, timeout_sec)
    if code != 200 or not body.strip():
        raise RuntimeError(
            f"BrowserStack devices.json query failed (HTTP {code}): "
            f"{sanitize_text(body[:250], user, key)}"
        )
    catalog = parse_devices_catalog(json.loads(body))
    if not catalog:
        raise RuntimeError("BrowserStack devices.json returned 0 real mobile devices.")
    return catalog, DEVICES_URL


def resolve_device_slots(
    slots: Sequence[DeviceSlot],
    catalog: Optional[Sequence[CatalogDevice]],
    *,
    platforms: Optional[Sequence[str]] = None,
    allow_unverified_plan: bool = False,
) -> List[Dict[str, Any]]:
    """Resolve target device slots against live or local BrowserStack device catalog."""
    allowed_plats = {p.strip().lower() for p in platforms} if platforms else {"android", "ios"}
    selected = [s for s in slots if s.platform in allowed_plats]

    if catalog is None:
        if not allow_unverified_plan:
            raise RuntimeError("Live execution requires a fetched BrowserStack device catalog.")
        out: List[Dict[str, Any]] = []
        for slot in selected:
            _, osv = split_device_string(slot.preferred)
            out.append(
                {
                    "slot_id": slot.slot_id,
                    "platform": slot.platform,
                    "silicon_vendor": slot.silicon_vendor,
                    "silicon_tier": slot.silicon_tier,
                    "form_factor": slot.form_factor,
                    "requested_device": slot.preferred,
                    "resolved_device": slot.preferred,
                    "resolved_os_version": osv,
                    "resolution_status": "planned_unverified_catalog",
                    "exact_match": False,
                    "note": "Dry-run plan without live catalog query.",
                }
            )
        return out

    by_plat_norm = {f"{d.platform}:{normalize_device_key(d.device_key)}": d for d in catalog}
    claimed: Set[str] = set()
    rows: List[Dict[str, Any]] = []

    def _eligible(dev: CatalogDevice, slot: DeviceSlot) -> bool:
        floor = max(
            MIN_IOS_OS_MAJOR if slot.platform == "ios" else MIN_ANDROID_OS_MAJOR,
            slot.min_os_major,
        )
        ck = f"{dev.platform}:{normalize_device_key(dev.device_key)}"
        return (
            dev.platform == slot.platform
            and dev.os_major >= floor
            and not dev.is_beta
            and ck not in claimed
        )

    for slot in selected:
        chosen: Optional[CatalogDevice] = None
        status = "unresolved"
        note: Optional[str] = None

        pref = by_plat_norm.get(f"{slot.platform}:{normalize_device_key(slot.preferred)}")
        if pref is not None and _eligible(pref, slot):
            chosen = pref
            status = "exact_match"

        if chosen is None:
            for fb in slot.fallbacks:
                cand = by_plat_norm.get(f"{slot.platform}:{normalize_device_key(fb)}")
                if cand is not None and _eligible(cand, slot):
                    chosen = cand
                    status = "fallback_match"
                    note = f"Preferred '{slot.preferred}' unavailable; resolved to '{cand.device_key}'."
                    break

        if chosen is None:
            pool = [d for d in catalog if d.form_factor == slot.form_factor and _eligible(d, slot)]
            if not pool:
                pool = [d for d in catalog if _eligible(d, slot)]
            if pool:
                chosen = pool[0]
                status = "catalog_auto_fallback"
                note = f"Auto-selected eligible catalog device '{chosen.device_key}'."

        if chosen is not None:
            claimed.add(f"{chosen.platform}:{normalize_device_key(chosen.device_key)}")
            rows.append(
                {
                    "slot_id": slot.slot_id,
                    "platform": slot.platform,
                    "silicon_vendor": slot.silicon_vendor,
                    "silicon_tier": slot.silicon_tier,
                    "form_factor": chosen.form_factor,
                    "requested_device": slot.preferred,
                    "resolved_device": chosen.device_key,
                    "resolved_os_version": chosen.os_version,
                    "resolution_status": status,
                    "exact_match": status == "exact_match",
                    "note": note,
                }
            )
        else:
            rows.append(
                {
                    "slot_id": slot.slot_id,
                    "platform": slot.platform,
                    "silicon_vendor": slot.silicon_vendor,
                    "silicon_tier": slot.silicon_tier,
                    "form_factor": slot.form_factor,
                    "requested_device": slot.preferred,
                    "resolved_device": None,
                    "resolved_os_version": None,
                    "resolution_status": "unresolved",
                    "exact_match": False,
                    "note": f"No eligible {slot.platform} device in live catalog.",
                }
            )
    return rows


def _safe_float(val: Any) -> Optional[float]:
    if isinstance(val, (int, float)) and not isinstance(val, bool) and math.isfinite(float(val)):
        return round(float(val), 3)
    return None


def _safe_int(val: Any) -> Optional[int]:
    if isinstance(val, bool):
        return None
    if isinstance(val, int):
        return val
    if isinstance(val, float) and math.isfinite(val):
        return int(round(val))
    return None


def extract_balanced_json_after(text: str, marker: str) -> List[Dict[str, Any]]:
    """Extract all valid JSON objects immediately following `marker` via brace balancing."""
    results: List[Dict[str, Any]] = []
    pos = 0
    while True:
        idx = text.find(marker, pos)
        if idx < 0:
            break
        start = text.find("{", idx + len(marker))
        if start < 0 or start - (idx + len(marker)) > 4:
            pos = idx + len(marker)
            continue
        depth = 0
        in_str = False
        esc = False
        end_idx = -1
        for i in range(start, len(text)):
            ch = text[i]
            if in_str:
                if esc:
                    esc = False
                elif ch == "\\":
                    esc = True
                elif ch == '"':
                    in_str = False
            else:
                if ch == '"':
                    in_str = True
                elif ch == "{":
                    depth += 1
                elif ch == "}":
                    depth -= 1
                    if depth == 0:
                        end_idx = i + 1
                        break
        if end_idx > start:
            try:
                obj = json.loads(text[start:end_idx])
                if isinstance(obj, dict):
                    results.append(obj)
            except ValueError:
                pass
            pos = end_idx
        else:
            pos = start + 1
    return results


def parse_session_logs(log_texts: Sequence[str]) -> Dict[str, Any]:
    """Parse SELFWARE_QWEN4_MOE_OFFLOAD_RECEIPT and TrafficStats lines from device logs."""
    combined = "\n".join(t for t in log_texts if t)
    receipts = extract_balanced_json_after(combined, RECEIPT_MARKER)
    traffic_deltas = [int(m.group(1)) for m in TRAFFICSTATS_RE.finditer(combined)]
    receipt = receipts[-1] if receipts else None
    return {
        "receipt": receipt,
        "receipt_count": len(receipts),
        "traffic_stats_deltas": traffic_deltas,
    }


def compute_qwen4_verdict(
    *,
    platform: str,
    total_ram_gib: Optional[float],
    free_flash_gib: Optional[float],
    jetsam_avail_mb: Optional[int] = None,
) -> Tuple[str, str]:
    """Compute honest Qwen4-35B-A3B-IQ2_S local placement verdict from measured hardware."""
    if total_ram_gib is None or free_flash_gib is None:
        return "PAIRED_LAN_REQUIRED", "Unmeasured RAM/flash hardware telemetry."
    jetsam_ok = True if (platform != "ios" or jetsam_avail_mb is None) else (jetsam_avail_mb >= 5120)
    if total_ram_gib >= QWEN4_MIN_RAM_GIB and jetsam_ok and free_flash_gib >= QWEN4_MIN_FLASH_GIB:
        return (
            "LOCAL_MMAP_EXPERT_LRU_ELIGIBLE",
            f"RAM {total_ram_gib:.2f} GiB >= 10 GiB & free flash {free_flash_gib:.1f} GiB >= 36 GiB",
        )
    if total_ram_gib >= QWEN4_MIN_RAM_GIB and jetsam_ok:
        return (
            "LOCAL_STORAGE_BLOCKED_NEEDS_36GB_FLASH",
            f"RAM {total_ram_gib:.2f} GiB ok, but free flash {free_flash_gib:.1f} GiB < 36 GiB",
        )
    js_note = f", JetSam {jetsam_avail_mb} MiB" if jetsam_avail_mb is not None else ""
    return (
        "PAIRED_LAN_REQUIRED",
        f"RAM {total_ram_gib:.2f} GiB < 10 GiB{js_note}; pair with local LAN Selfware node",
    )


def extract_device_record(
    *,
    slot: Mapping[str, Any],
    device_key: str,
    build_id: Optional[str],
    session_id: Optional[str],
    dashboard_url: Optional[str],
    session_status: str,
    testcases_passed: int,
    testcases_total: int,
    parsed_logs: Mapping[str, Any],
) -> Dict[str, Any]:
    """Normalize Android & iOS Qwen4 MoE offload receipts into one structured record."""
    plat = str(slot.get("platform") or "android").lower()
    r = parsed_logs.get("receipt") if isinstance(parsed_logs.get("receipt"), dict) else {}
    td_list = parsed_logs.get("traffic_stats_deltas") or []

    total_ram_mb = _safe_int(r.get("total_ram_mb"))
    total_ram_gib = _safe_float(r.get("total_ram_gib"))
    if total_ram_gib is None and isinstance(total_ram_mb, int) and total_ram_mb > 0:
        total_ram_gib = round(total_ram_mb / 1024.0, 3)
    free_flash_gib = _safe_float(r.get("free_flash_gib"))
    jetsam_mb = _safe_int(r.get("jetsam_avail_mb"))

    verdict = str(r.get("verdict") or "")
    verdict_reason = str(r.get("verdict_reason") or "")
    if verdict not in VALID_VERDICTS:
        if r:
            verdict, verdict_reason = compute_qwen4_verdict(
                platform=plat,
                total_ram_gib=total_ram_gib,
                free_flash_gib=free_flash_gib,
                jetsam_avail_mb=jetsam_mb,
            )
        else:
            verdict = "UNMEASURED"
            verdict_reason = "No live receipt parsed yet."

    cold_io_ms = _safe_float(r.get("cold_io_ms_per_token"))
    lru25_ms = _safe_float(r.get("lru25_ms_per_token"))
    lru50_ms = _safe_float(r.get("lru50_ms_per_token"))
    lru50_speedup = (
        round(cold_io_ms / lru50_ms, 2)
        if isinstance(cold_io_ms, float) and isinstance(lru50_ms, float) and lru50_ms > 0
        else None
    )

    egress_bytes = _safe_int(r.get("cloud_egress_bytes"))
    if egress_bytes is None and td_list:
        egress_bytes = max(td_list)
    zero_egress = bool(r.get("zero_egress_verified")) if r else False
    if egress_bytes is not None and egress_bytes != 0:
        zero_egress = False

    return {
        "slot_id": slot.get("slot_id"),
        "platform": plat,
        "silicon_vendor": slot.get("silicon_vendor"),
        "silicon_tier": slot.get("silicon_tier"),
        "form_factor": slot.get("form_factor"),
        "device_key": device_key,
        "device_model": str(r.get("device_model") or split_device_string(device_key)[0]),
        "soc_model": str(r.get("soc_model") or slot.get("silicon_tier") or "unknown"),
        "os_version": str(r.get("os_version") or split_device_string(device_key)[1]),
        "build_id": build_id,
        "session_id": session_id,
        "dashboard_url": dashboard_url,
        "session_status": session_status,
        "testcases_passed": testcases_passed,
        "testcases_total": testcases_total,
        "receipt_present": bool(r),
        "hardware": {
            "cpu_cores": _safe_int(r.get("cpu_cores")),
            "page_size_bytes": _safe_int(r.get("page_size_bytes")),
            "total_ram_mb": total_ram_mb,
            "total_ram_gib": total_ram_gib,
            "avail_ram_mb": _safe_int(r.get("avail_ram_mb")),
            "os_memory_ceiling_mb": _safe_int(r.get("os_memory_ceiling_mb")),
            "os_memory_ceiling_source": r.get("os_memory_ceiling_source"),
            "lmk_threshold_mb": _safe_int(r.get("lmk_threshold_mb")),
            "low_memory_flag": r.get("low_memory_flag"),
            "jetsam_avail_mb": jetsam_mb,
            "process_rss_mb": _safe_float(r.get("process_rss_mb")),
            "free_flash_gib": free_flash_gib,
            "total_flash_gib": _safe_float(r.get("total_flash_gib")),
        },
        "benchmarks": {
            "flash_write_fsync_mb_s": _safe_float(r.get("flash_write_fsync_mb_s")),
            "cold_io_ms_per_token": cold_io_ms,
            "cold_io_mb_s": _safe_float(r.get("cold_io_mb_s")),
            "cold_io_us_per_expert": _safe_float(r.get("cold_io_us_per_expert")),
            "cold_mmap_ms_per_token": _safe_float(r.get("cold_mmap_ms_per_token")),
            "cold_mmap_mb_s": _safe_float(r.get("cold_mmap_mb_s")),
            "cold_mmap_us_per_expert": _safe_float(r.get("cold_mmap_us_per_expert")),
            "mmap_major_faults": _safe_int(r.get("mmap_major_faults")),
            "mmap_minor_faults": _safe_int(r.get("mmap_minor_faults")),
            "lru25_hit_rate_pct": _safe_float(r.get("lru25_hit_rate_pct")),
            "lru25_ms_per_token": lru25_ms,
            "lru25_effective_mb_s": _safe_float(r.get("lru25_effective_mb_s")),
            "lru25_us_per_expert": _safe_float(r.get("lru25_us_per_expert")),
            "lru50_hit_rate_pct": _safe_float(r.get("lru50_hit_rate_pct")),
            "lru50_ms_per_token": lru50_ms,
            "lru50_effective_mb_s": _safe_float(r.get("lru50_effective_mb_s")),
            "lru50_us_per_expert": _safe_float(r.get("lru50_us_per_expert")),
            "lru50_speedup_vs_cold_io": lru50_speedup,
            "iq2_s_layer_ms": _safe_float(r.get("iq2_s_layer_ms")),
            "iq2_s_cpu_gb_s": _safe_float(r.get("iq2_s_cpu_gb_s")),
            "iq2_s_proj_40l_ms": _safe_float(r.get("iq2_s_proj_40l_ms")),
            "proj_tok_s_cold": _safe_float(r.get("proj_tok_s_cold")),
            "proj_tok_s_lru25": _safe_float(r.get("proj_tok_s_lru25")),
            "proj_tok_s_lru50": _safe_float(r.get("proj_tok_s_lru50")),
            "ple_ngram_mean_us": _safe_float(r.get("ple_ngram_mean_us")),
            "ple_ngram_p50_us": _safe_float(r.get("ple_ngram_p50_us")),
            "ple_ngram_p95_us": _safe_float(r.get("ple_ngram_p95_us")),
        },
        "feasibility": {
            "verdict": verdict,
            "verdict_reason": verdict_reason,
            "local_without_ple_storage_ok": r.get("local_without_ple_storage_ok"),
        },
        "egress": {
            "cloud_egress_bytes": egress_bytes,
            "egress_method": r.get("egress_method"),
            "zero_egress_verified": zero_egress,
            "traffic_stats_deltas": list(td_list),
        },
    }


# ---------------------------------------------------------------------------
# Pure-Python Stdlib PNG Chart Canvas & Bitmap Font (Zero External Deps)
# ---------------------------------------------------------------------------

_PNG_SIG = b"\x89PNG\r\n\x1a\n"

_FONT_5X7: Dict[str, Tuple[str, ...]] = {
    "A": ("01110", "10001", "10001", "11111", "10001", "10001", "10001"),
    "B": ("11110", "10001", "10001", "11110", "10001", "10001", "11110"),
    "C": ("01111", "10000", "10000", "10000", "10000", "10000", "01111"),
    "D": ("11110", "10001", "10001", "10001", "10001", "10001", "11110"),
    "E": ("11111", "10000", "10000", "11110", "10000", "10000", "11111"),
    "F": ("11111", "10000", "10000", "11110", "10000", "10000", "10000"),
    "G": ("01111", "10000", "10000", "10111", "10001", "10001", "01110"),
    "H": ("10001", "10001", "10001", "11111", "10001", "10001", "10001"),
    "I": ("11111", "00100", "00100", "00100", "00100", "00100", "11111"),
    "J": ("00111", "00010", "00010", "00010", "00010", "10010", "01100"),
    "K": ("10001", "10010", "10100", "11000", "10100", "10010", "10001"),
    "L": ("10000", "10000", "10000", "10000", "10000", "10000", "11111"),
    "M": ("10001", "11011", "10101", "10101", "10001", "10001", "10001"),
    "N": ("10001", "11001", "10101", "10011", "10001", "10001", "10001"),
    "O": ("01110", "10001", "10001", "10001", "10001", "10001", "01110"),
    "P": ("11110", "10001", "10001", "11110", "10000", "10000", "10000"),
    "Q": ("01110", "10001", "10001", "10001", "10101", "10010", "01101"),
    "R": ("11110", "10001", "10001", "11110", "10100", "10010", "10001"),
    "S": ("01111", "10000", "10000", "01110", "00001", "00001", "11110"),
    "T": ("11111", "00100", "00100", "00100", "00100", "00100", "00100"),
    "U": ("10001", "10001", "10001", "10001", "10001", "10001", "01110"),
    "V": ("10001", "10001", "10001", "10001", "10001", "01010", "00100"),
    "W": ("10001", "10001", "10001", "10101", "10101", "11011", "10001"),
    "X": ("10001", "10001", "01010", "00100", "01010", "10001", "10001"),
    "Y": ("10001", "10001", "01010", "00100", "00100", "00100", "00100"),
    "Z": ("11111", "00001", "00010", "00100", "01000", "10000", "11111"),
    "0": ("01110", "10011", "10101", "10101", "11001", "10001", "01110"),
    "1": ("00100", "01100", "00100", "00100", "00100", "00100", "01110"),
    "2": ("01110", "10001", "00001", "00110", "01000", "10000", "11111"),
    "3": ("11110", "00001", "00001", "01110", "00001", "00001", "11110"),
    "4": ("00010", "00110", "01010", "10010", "11111", "00010", "00010"),
    "5": ("11111", "10000", "11110", "00001", "00001", "10001", "01110"),
    "6": ("01110", "10000", "11110", "10001", "10001", "10001", "01110"),
    "7": ("11111", "00001", "00010", "00100", "01000", "01000", "01000"),
    "8": ("01110", "10001", "10001", "01110", "10001", "10001", "01110"),
    "9": ("01110", "10001", "10001", "01111", "00001", "00010", "01100"),
    ".": ("00000", "00000", "00000", "00000", "00000", "01100", "01100"),
    ",": ("00000", "00000", "00000", "00000", "00110", "00100", "01000"),
    ":": ("00000", "01100", "01100", "00000", "01100", "01100", "00000"),
    "-": ("00000", "00000", "00000", "11111", "00000", "00000", "00000"),
    "+": ("00000", "00100", "00100", "11111", "00100", "00100", "00000"),
    "/": ("00001", "00010", "00010", "00100", "01000", "01000", "10000"),
    "_": ("00000", "00000", "00000", "00000", "00000", "00000", "11111"),
    "(": ("00010", "00100", "01000", "01000", "01000", "00100", "00010"),
    ")": ("01000", "00100", "00010", "00010", "00010", "00100", "01000"),
    "|": ("00100", "00100", "00100", "00100", "00100", "00100", "00100"),
    "%": ("11001", "11010", "00010", "00100", "01000", "01011", "10011"),
    "#": ("01010", "01010", "11111", "01010", "11111", "01010", "01010"),
    "<": ("00010", "00100", "01000", "10000", "01000", "00100", "00010"),
    ">": ("01000", "00100", "00010", "00001", "00010", "00100", "01000"),
    "=": ("00000", "00000", "11111", "00000", "11111", "00000", "00000"),
    " ": ("00000", "00000", "00000", "00000", "00000", "00000", "00000"),
}


def _png_chunk(tag: bytes, data: bytes) -> bytes:
    crc = zlib.crc32(tag + data) & 0xFFFFFFFF
    return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", crc)


def encode_png_rgb(width: int, height: int, rgb_bytes: bytes) -> bytes:
    stride = width * 3
    if len(rgb_bytes) != stride * height:
        raise ValueError(f"Expected {stride * height} RGB bytes, got {len(rgb_bytes)}")
    raw = bytearray()
    for y in range(height):
        raw.append(0)
        raw.extend(rgb_bytes[y * stride : (y + 1) * stride])
    ihdr = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    idat = zlib.compress(bytes(raw), level=6)
    return _PNG_SIG + _png_chunk(b"IHDR", ihdr) + _png_chunk(b"IDAT", idat) + _png_chunk(b"IEND", b"")


def inspect_png_header(png_bytes: bytes) -> Tuple[int, int]:
    if len(png_bytes) < 33 or png_bytes[:8] != _PNG_SIG or png_bytes[12:16] != b"IHDR":
        raise ValueError("Invalid PNG header")
    width, height = struct.unpack(">II", png_bytes[16:24])
    return int(width), int(height)


class _ChartCanvas:
    def __init__(self, width: int, height: int, bg_rgb: Tuple[int, int, int]) -> None:
        self.width = width
        self.height = height
        self.buf = bytearray(bytes(bg_rgb) * (width * height))

    def fill_rect(self, x0: int, y0: int, x1: int, y1: int, rgb: Tuple[int, int, int]) -> None:
        xa, xb = max(0, x0), min(self.width, x1)
        ya, yb = max(0, y0), min(self.height, y1)
        if xa >= xb or ya >= yb:
            return
        row = bytes(rgb) * (xb - xa)
        w = self.width
        for y in range(ya, yb):
            off = (y * w + xa) * 3
            self.buf[off : off + len(row)] = row

    def fill_rounded_rect(
        self, x0: int, y0: int, x1: int, y1: int, rgb: Tuple[int, int, int], r: int = 4
    ) -> None:
        if x1 - x0 <= 2 * r or y1 - y0 <= 2 * r:
            self.fill_rect(x0, y0, x1, y1, rgb)
            return
        self.fill_rect(x0 + r, y0, x1 - r, y1, rgb)
        self.fill_rect(x0, y0 + r, x1, y1 - r, rgb)
        for dy in range(r):
            inset = int(round(r - math.sqrt(max(0.0, r * r - (r - dy - 0.5) ** 2))))
            self.fill_rect(x0 + inset, y0 + dy, x1 - inset, y0 + dy + 1, rgb)
            self.fill_rect(x0 + inset, y1 - dy - 1, x1 - inset, y1 - dy, rgb)

    def stroke_rect(
        self, x0: int, y0: int, x1: int, y1: int, rgb: Tuple[int, int, int], t: int = 1
    ) -> None:
        self.fill_rect(x0, y0, x1, y0 + t, rgb)
        self.fill_rect(x0, y1 - t, x1, y1, rgb)
        self.fill_rect(x0, y0, x0 + t, y1, rgb)
        self.fill_rect(x1 - t, y0, x1, y1, rgb)

    @staticmethod
    def measure_text(text: str, scale: int = 2) -> Tuple[int, int]:
        if not text:
            return 0, 7 * scale
        return (len(text) * 6 - 1) * scale, 7 * scale

    def draw_text(
        self,
        x: int,
        y: int,
        text: str,
        rgb: Tuple[int, int, int],
        scale: int = 2,
        max_px: Optional[int] = None,
    ) -> int:
        s = text.upper()
        if max_px is not None:
            max_chars = max(1, (max_px + scale) // (6 * scale))
            if len(s) > max_chars:
                s = s[: max(1, max_chars - 2)] + ".."
        cx = x
        for ch in s:
            glyph = _FONT_5X7.get(ch, _FONT_5X7[" "])
            for r_idx, bits in enumerate(glyph):
                for c_idx, bit in enumerate(bits):
                    if bit == "1":
                        self.fill_rect(
                            cx + c_idx * scale,
                            y + r_idx * scale,
                            cx + (c_idx + 1) * scale,
                            y + (r_idx + 1) * scale,
                            rgb,
                        )
            cx += 6 * scale
        return cx

    def draw_badge(
        self,
        x: int,
        y: int,
        label: str,
        bg_rgb: Tuple[int, int, int],
        fg_rgb: Tuple[int, int, int],
        scale: int = 2,
        pad_x: int = 8,
        pad_y: int = 5,
    ) -> int:
        tw, th = self.measure_text(label, scale)
        w = tw + 2 * pad_x
        h = th + 2 * pad_y
        self.fill_rounded_rect(x, y, x + w, y + h, bg_rgb, r=5)
        self.draw_text(x + pad_x, y + pad_y, label, fg_rgb, scale=scale)
        return x + w

    def to_png_bytes(self) -> bytes:
        return encode_png_rgb(self.width, self.height, bytes(self.buf))


def _verdict_badge_style(verdict: str) -> Tuple[str, Tuple[int, int, int]]:
    if verdict == "LOCAL_MMAP_EXPERT_LRU_ELIGIBLE":
        return "LOCAL ELIG", (21, 128, 61)
    if verdict == "LOCAL_STORAGE_BLOCKED_NEEDS_36GB_FLASH":
        return "FLASH<36G", (180, 83, 9)
    if verdict == "PAIRED_LAN_REQUIRED":
        return "PAIRED LAN", (190, 18, 60)
    return "PLANNED", (51, 65, 85)


def _vendor_accent(record: Mapping[str, Any]) -> Tuple[int, int, int]:
    v = str(record.get("silicon_vendor") or "").lower()
    if v == "apple":
        return (56, 189, 248)
    if v == "google":
        return (245, 158, 11)
    if v == "qualcomm":
        return (16, 185, 129)
    if v == "mediatek":
        return (244, 63, 94)
    return (148, 163, 184)


def render_leaderboard_png(
    records: Sequence[Mapping[str, Any]],
    output_path: pathlib.Path,
    *,
    mode: str = "live",
    timestamp_utc: Optional[str] = None,
) -> Dict[str, Any]:
    """Render a crisp zero-overlap pure-Python PNG MoE offload leaderboard."""
    ts = timestamp_utc or dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%d %H:%M UTC")
    ranked = sorted(
        records,
        key=lambda r: (
            1 if (r.get("feasibility") or {}).get("verdict") == "LOCAL_MMAP_EXPERT_LRU_ELIGIBLE" else 0,
            float((r.get("benchmarks") or {}).get("lru50_effective_mb_s") or -1.0),
            float((r.get("benchmarks") or {}).get("cold_io_mb_s") or -1.0),
            str(r.get("device_key") or ""),
        ),
        reverse=True,
    )

    width = 1760
    row_h = 82
    header_end = 206
    rows_h = max(1, len(ranked)) * row_h
    kpi_y = header_end + rows_h + 18
    height = kpi_y + 116 + 40

    bg = (11, 17, 32)
    card_dark = (17, 24, 39)
    row_a = (15, 23, 42)
    row_b = (20, 30, 50)
    border = (38, 52, 77)
    fg = (241, 245, 249)
    muted = (148, 163, 184)
    track_bg = (30, 41, 59)
    cold_col = (56, 189, 248)
    warm_col = (16, 185, 129)

    c = _ChartCanvas(width, height, bg)

    c.fill_rounded_rect(28, 18, width - 28, 114, card_dark, r=8)
    c.stroke_rect(28, 18, width - 28, 114, border, t=1)
    c.draw_text(46, 32, "QWEN4-35B-A3B-IQ2_S MOE OFFLOAD LEADERBOARD", fg, scale=3, max_px=1140)
    pass_cnt = sum(1 for r in ranked if str(r.get("session_status", "")).lower() == "passed")
    zero_cnt = sum(1 for r in ranked if (r.get("egress") or {}).get("zero_egress_verified"))
    elig_cnt = sum(
        1 for r in ranked if (r.get("feasibility") or {}).get("verdict") == "LOCAL_MMAP_EXPERT_LRU_ELIGIBLE"
    )
    sub = f"{len(ranked)} REAL DEVICES | 12.47G IQ2_S + 20.27G PLE | 8/256 EXPERTS X 40L | {ts}"
    c.draw_text(46, 74, sub, muted, scale=2, max_px=1140)

    mode_lbl = "LIVE MEASURED" if mode == "live" else "DRY-RUN PLAN"
    mode_bg = (22, 101, 52) if mode == "live" else (30, 64, 175)
    eg_lbl = f"0 B TX {zero_cnt}/{len(ranked)}"
    eg_bg = (15, 118, 110) if (ranked and zero_cnt == len(ranked)) else (71, 85, 105)
    st_lbl = f"{pass_cnt}/{len(ranked)} PASS"
    st_bg = (21, 128, 61) if (ranked and pass_cnt == len(ranked)) else (180, 83, 9)

    rx = width - 46
    for lbl, bcol in ((eg_lbl, eg_bg), (st_lbl, st_bg), (mode_lbl, mode_bg)):
        tw, _ = c.measure_text(lbl, 2)
        bw = tw + 16
        rx -= bw
        c.draw_badge(rx, 46, lbl, bcol, (248, 250, 252), scale=2, pad_x=8, pad_y=6)
        rx -= 10

    legend = (
        ("COLD FLASH/MMAP MB/S", cold_col),
        ("WARM ZIPF LRU50 MB/S", warm_col),
        ("LOCAL ELIGIBLE (RAM>=10G, FLASH>=36G)", (21, 128, 61)),
        ("FLASH < 36G", (180, 83, 9)),
        ("PAIRED LAN REQ", (190, 18, 60)),
    )
    lx = 44
    for lname, lcol in legend:
        c.fill_rounded_rect(lx, 132, lx + 16, 148, lcol, r=3)
        lx = c.draw_text(lx + 24, 133, lname, muted, scale=2) + 24

    c.fill_rect(28, 166, width - 28, 200, card_dark)
    c.stroke_rect(28, 166, width - 28, 200, border, t=1)
    c.draw_text(44, 176, "DEVICE / SILICON", muted, scale=2)
    c.draw_text(432, 176, "COLD FLASH VS WARM ZIPF LRU50 (MB/S)", muted, scale=2)
    c.draw_text(960, 176, "RAM / CEILING", muted, scale=2)
    c.draw_text(1190, 176, "FREE FLASH", muted, scale=2)
    c.draw_text(1360, 176, "PLE / TOK/S", muted, scale=2)
    c.draw_text(1546, 176, "VERDICT / TX", muted, scale=2)

    all_mbs = [
        float(v)
        for r in ranked
        for v in (
            (r.get("benchmarks") or {}).get("cold_io_mb_s"),
            (r.get("benchmarks") or {}).get("lru50_effective_mb_s"),
        )
        if isinstance(v, (int, float)) and v > 0
    ]
    max_mbs = max(all_mbs) if all_mbs else 1000.0
    max_mbs = max(max_mbs, 1.0)

    for idx, rec in enumerate(ranked):
        ry = header_end + idx * row_h
        c.fill_rounded_rect(28, ry + 3, width - 28, ry + row_h - 4, row_a if idx % 2 == 0 else row_b, r=6)
        vcol = _vendor_accent(rec)
        c.fill_rect(28, ry + 8, 34, ry + row_h - 9, vcol)
        c.draw_text(44, ry + 30, f"#{idx + 1}", vcol, scale=2)

        hw = rec.get("hardware") or {}
        bm = rec.get("benchmarks") or {}
        fs = rec.get("feasibility") or {}
        eg = rec.get("egress") or {}

        c.draw_text(82, ry + 15, str(rec.get("device_key") or "UNKNOWN"), fg, scale=2, max_px=340)
        sub_dev = f"{rec.get('silicon_tier') or ''} | {str(rec.get('platform') or '').upper()}"
        c.draw_text(82, ry + 45, sub_dev, muted, scale=2, max_px=340)

        bar_x0, bar_x1 = 432, 790
        c.fill_rounded_rect(bar_x0, ry + 14, bar_x1, ry + 36, track_bg, r=4)
        c.fill_rounded_rect(bar_x0, ry + 44, bar_x1, ry + 66, track_bg, r=4)

        cold_v = bm.get("cold_io_mb_s")
        if isinstance(cold_v, (int, float)) and cold_v > 0:
            fw = max(12, int(round((bar_x1 - bar_x0) * (float(cold_v) / max_mbs))))
            c.fill_rounded_rect(bar_x0, ry + 14, bar_x0 + fw, ry + 36, cold_col, r=4)
            c.draw_text(802, ry + 18, f"C {float(cold_v):.0f}MB/S", cold_col, scale=2, max_px=148)
        else:
            c.draw_text(802, ry + 18, "C PENDING" if mode != "live" else "C N/A", muted, scale=2, max_px=148)

        warm_v = bm.get("lru50_effective_mb_s")
        if isinstance(warm_v, (int, float)) and warm_v > 0:
            fw2 = max(12, int(round((bar_x1 - bar_x0) * (float(warm_v) / max_mbs))))
            c.fill_rounded_rect(bar_x0, ry + 44, bar_x0 + fw2, ry + 66, warm_col, r=4)
            c.draw_text(802, ry + 48, f"L {float(warm_v):.0f}MB/S", warm_col, scale=2, max_px=148)
        else:
            c.draw_text(802, ry + 48, "L PENDING" if mode != "live" else "L N/A", muted, scale=2, max_px=148)

        ram_g = hw.get("total_ram_gib")
        ram_top = f"{float(ram_g):.1f}G RAM" if isinstance(ram_g, (int, float)) else "RAM N/A"
        js_mb = hw.get("jetsam_avail_mb")
        ceil_mb = hw.get("os_memory_ceiling_mb")
        if isinstance(js_mb, int):
            ceil_sub = f"JETSAM {js_mb}M"
        elif isinstance(ceil_mb, int):
            ceil_sub = f"VM {ceil_mb}M/LMK {hw.get('lmk_threshold_mb') or 0}M"
        else:
            ceil_sub = "CEILING N/A"
        c.draw_text(960, ry + 15, ram_top, fg, scale=2, max_px=220)
        c.draw_text(960, ry + 45, ceil_sub, muted, scale=2, max_px=220)

        fl_g = hw.get("free_flash_gib")
        fl_top = f"{float(fl_g):.1f}G FREE" if isinstance(fl_g, (int, float)) else "FLASH N/A"
        fl_col = (52, 211, 153) if isinstance(fl_g, (int, float)) and fl_g >= QWEN4_MIN_FLASH_GIB else (251, 191, 36)
        tot_g = hw.get("total_flash_gib")
        fl_sub = f"OF {float(tot_g):.0f}G" if isinstance(tot_g, (int, float)) else "NEED 36G"
        c.draw_text(1190, ry + 15, fl_top, fl_col if isinstance(fl_g, (int, float)) else muted, scale=2, max_px=160)
        c.draw_text(1190, ry + 45, fl_sub, muted, scale=2, max_px=160)

        ple_us = bm.get("ple_ngram_mean_us")
        ple_txt = f"PLE {float(ple_us):.0f}US" if isinstance(ple_us, (int, float)) else "PLE N/A"
        tok_v = bm.get("proj_tok_s_lru50")
        tok_txt = f"{float(tok_v):.2f} TOK/S" if isinstance(tok_v, (int, float)) else "TOK/S N/A"
        c.draw_text(1360, ry + 15, ple_txt, fg, scale=2, max_px=176)
        c.draw_text(1360, ry + 45, tok_txt, cold_col if isinstance(tok_v, (int, float)) else muted, scale=2, max_px=176)

        v_lbl, v_bg = _verdict_badge_style(str(fs.get("verdict") or "UNMEASURED"))
        c.draw_badge(1546, ry + 10, v_lbl, v_bg, (248, 250, 252), scale=2, pad_x=8, pad_y=4)
        z_ok = bool(eg.get("zero_egress_verified"))
        z_lbl, z_bg = ("0 B TX", (15, 118, 110)) if z_ok else (("PLAN", (51, 65, 85)) if mode != "live" else ("CHK", (180, 83, 9)))
        c.draw_badge(1546, ry + 44, z_lbl, z_bg, (248, 250, 252), scale=2, pad_x=8, pad_y=4)

    cold_vals = [float((r.get("benchmarks") or {}).get("cold_io_mb_s")) for r in ranked if isinstance((r.get("benchmarks") or {}).get("cold_io_mb_s"), (int, float))]
    hit50_vals = [float((r.get("benchmarks") or {}).get("lru50_hit_rate_pct")) for r in ranked if isinstance((r.get("benchmarks") or {}).get("lru50_hit_rate_pct"), (int, float))]
    ple_vals = [float((r.get("benchmarks") or {}).get("ple_ngram_mean_us")) for r in ranked if isinstance((r.get("benchmarks") or {}).get("ple_ngram_mean_us"), (int, float))]
    kpis = (
        (
            "PEAK COLD FLASH PAGE-IN",
            f"{max(cold_vals):.0f} MB/S" if cold_vals else "DRY-RUN",
            "320 X 256K SLABS / TOKEN",
            cold_col,
        ),
        (
            "WARM ZIPF S=1.15 LRU50",
            f"{sum(hit50_vals)/len(hit50_vals):.1f}% HIT" if hit50_vals else "16 TOK X 320E",
            "128/256 HOT EXPERTS IN RAM",
            warm_col,
        ),
        (
            "SSD --PLE 6K N-GRAM",
            f"MED {sorted(ple_vals)[len(ple_vals)//2]:.0f} US" if ple_vals else "256 LOOKUPS",
            "RANDOM 6144B FLASH READ",
            (245, 158, 11),
        ),
        (
            "QWEN4 LOCAL ELIGIBLE",
            f"{elig_cnt}/{len(ranked)} LOCAL",
            f"0 B EGRESS ({zero_cnt}/{len(ranked)})",
            (20, 184, 166),
        ),
    )
    card_w = 414
    for i, (kt, kv, ks, kcol) in enumerate(kpis):
        kx0 = 28 + i * (card_w + 16)
        c.fill_rounded_rect(kx0, kpi_y, kx0 + card_w, kpi_y + 104, card_dark, r=8)
        c.stroke_rect(kx0, kpi_y, kx0 + card_w, kpi_y + 104, border, t=1)
        c.fill_rect(kx0, kpi_y, kx0 + card_w, kpi_y + 4, kcol)
        c.draw_text(kx0 + 16, kpi_y + 18, kt, muted, scale=2, max_px=card_w - 32)
        c.draw_text(kx0 + 16, kpi_y + 44, kv, kcol, scale=3, max_px=card_w - 32)
        c.draw_text(kx0 + 16, kpi_y + 76, ks, fg, scale=2, max_px=card_w - 32)

    c.draw_text(
        44,
        kpi_y + 120,
        f"SCHEMA {SCHEMA_VERSION} | BATCH_SIZE <= {MAX_CONCURRENT_SESSIONS} | STDLIB-ONLY PNG",
        muted,
        scale=2,
        max_px=width - 88,
    )
    output_path.parent.mkdir(parents=True, exist_ok=True)
    png_bytes = c.to_png_bytes()
    output_path.write_bytes(png_bytes)
    w_chk, h_chk = inspect_png_header(png_bytes)
    return {
        "path": str(output_path),
        "width": w_chk,
        "height": h_chk,
        "size_bytes": len(png_bytes),
        "sha256": hashlib.sha256(png_bytes).hexdigest(),
    }


# ---------------------------------------------------------------------------
# Live BrowserStack App Automate Executor (Espresso v2 & XCUITest v2, batch<=2)
# ---------------------------------------------------------------------------


def _curl_call(
    method: str,
    url: str,
    user: str,
    key: str,
    *,
    json_body: Optional[Dict[str, Any]] = None,
    form_file: Optional[pathlib.Path] = None,
    timeout: int = 420,
    use_auth: bool = True,
) -> Tuple[int, str]:
    clean_url = url.split("#", 1)[0]
    cmd = ["curl", "-sS", "-L", "--http1.1", "--max-time", str(timeout), "-X", method]
    stdin_data: Optional[str] = None
    if use_auth:
        cmd.extend(["-K", "-"])
        stdin_data = f'user = "{user}:{key}"\n'
    if json_body is not None:
        cmd.extend(["-H", "Content-Type: application/json", "-d", json.dumps(json_body)])
    if form_file is not None:
        cmd.extend(["-F", f"file=@{form_file}"])
    cmd.extend(["-w", "\n%{http_code}", clean_url])

    last_err = ""
    for attempt in range(1, 4):
        proc = subprocess.run(cmd, input=stdin_data, text=True, capture_output=True)
        if proc.returncode == 0:
            parts = proc.stdout.rsplit("\n", 1)
            body = parts[0] if len(parts) == 2 else ""
            code = int(parts[1].strip()) if len(parts) == 2 and parts[1].strip().isdigit() else 0
            if code in (429, 500, 502, 503, 504) and attempt < 3:
                time.sleep(6 * attempt)
                continue
            return code, body
        last_err = sanitize_text(proc.stderr.strip(), user, key)
        if attempt < 3:
            time.sleep(6 * attempt)
    raise RuntimeError(f"curl error on {sanitize_text(clean_url, user, key)}: {last_err[:300]}")


def _fetch_text_log(url: str, user: str, key: str) -> Optional[str]:
    clean = url.split("#", 1)[0]
    use_auth = "browserstack.com" in urllib.parse.urlparse(clean).netloc
    code, body = _curl_call("GET", clean, user, key, timeout=120, use_auth=use_auth)
    if code == 200 and body and not body.lstrip().startswith("<!DOCTYPE"):
        return body
    code2, body2 = _curl_call("GET", clean, user, key, timeout=120, use_auth=not use_auth)
    if code2 == 200 and body2 and not body2.lstrip().startswith("<!DOCTYPE"):
        return body2
    return None


def _upload_bs_file(
    api_base: str, endpoint: str, file_path: pathlib.Path, resp_key: str, user: str, key: str
) -> str:
    if not file_path.is_file():
        raise FileNotFoundError(f"Required mobile artifact not found: {file_path}")
    print(f"[upload] {file_path.name} ({file_path.stat().st_size / (1024 * 1024):.1f} MiB) -> {endpoint}", flush=True)
    code, body = _curl_call("POST", f"{api_base}/{endpoint}", user, key, form_file=file_path, timeout=600)
    parsed = json.loads(body) if body.strip() else {}
    url = parsed.get(resp_key)
    if code not in (200, 201) or not url:
        raise RuntimeError(
            f"Upload to {api_base}/{endpoint} failed (HTTP {code}): "
            f"{sanitize_text(body, user, key)[:400]}"
        )
    return str(url)


def _extract_build_sessions(build_json: Mapping[str, Any]) -> List[Dict[str, Any]]:
    found: List[Dict[str, Any]] = []
    devices = build_json.get("devices")
    if isinstance(devices, dict):
        for dev, info in devices.items():
            if not isinstance(info, dict):
                continue
            sid = info.get("session_id") or info.get("id")
            if sid:
                found.append({"device": str(dev), "session_id": str(sid), "info": info})
            for sub in info.get("sessions") or []:
                if isinstance(sub, dict) and sub.get("id"):
                    found.append({"device": str(dev), "session_id": str(sub["id"]), "info": sub})
    elif isinstance(devices, list):
        for item in devices:
            if not isinstance(item, dict):
                continue
            dev = str(item.get("device") or item.get("name") or "unknown")
            osv = item.get("os_version")
            if osv and str(osv) not in dev:
                dev = f"{dev}-{osv}"
            sid = item.get("session_id") or item.get("id")
            if sid:
                found.append({"device": dev, "session_id": str(sid), "info": item})
            for sub in item.get("sessions") or []:
                if isinstance(sub, dict) and sub.get("id"):
                    found.append({"device": dev, "session_id": str(sub["id"]), "info": sub})
    seen: Set[str] = set()
    uniq: List[Dict[str, Any]] = []
    for s in found:
        if s["session_id"] not in seen:
            seen.add(s["session_id"])
            uniq.append(s)
    return uniq


def _iter_session_testcases(detail: Mapping[str, Any]) -> List[Dict[str, Any]]:
    raw = detail.get("testcases")
    if isinstance(raw, dict):
        raw = raw.get("data", [])
    if not isinstance(raw, list):
        return []
    out: List[Dict[str, Any]] = []
    for item in raw:
        if not isinstance(item, dict):
            continue
        if isinstance(item.get("testcases"), list):
            cls_name = item.get("class") or item.get("name")
            for tc in item["testcases"]:
                if isinstance(tc, dict):
                    copy_tc = dict(tc)
                    if cls_name and not copy_tc.get("class"):
                        copy_tc["class"] = cls_name
                    out.append(copy_tc)
        else:
            out.append(item)
    return out


def _collect_session_logs(
    api_base: str,
    platform: str,
    build_id: str,
    sid: str,
    detail: Mapping[str, Any],
    tcs: Sequence[Mapping[str, Any]],
    dev_dir: pathlib.Path,
    user: str,
    key: str,
) -> List[str]:
    urls: List[Tuple[str, str]] = []
    for k, kind in (
        ("device_logs", "device"),
        ("device_log", "device"),
        ("deviceLogs", "device"),
        ("instrumentation_log", "instrumentation"),
        ("instrumentation_logs", "instrumentation"),
        ("test_logs", "test"),
        ("xcuitest_log", "test"),
        ("logs", "session"),
    ):
        v = detail.get(k)
        if isinstance(v, str) and v.startswith("http"):
            urls.append((kind, v))
    for tc in tcs:
        for k, kind in (
            ("device_log", "tc_device"),
            ("device_logs", "tc_device"),
            ("instrumentation_log", "tc_instr"),
            ("test_logs", "tc_test"),
            ("logs", "tc_log"),
        ):
            v = tc.get(k)
            if isinstance(v, str) and v.startswith("http"):
                urls.append((kind, v))
    base_sess = f"{api_base}/builds/{build_id}/sessions/{sid}"
    urls.append(("devicelogs_api", f"{base_sess}/devicelogs"))
    if platform == "android":
        urls.append(("instrlogs_api", f"{base_sess}/instrumentationlogs"))
    else:
        urls.append(("testlogs_api", f"{base_sess}/testlogs"))
        urls.append(("xcuitestlogs_api", f"{base_sess}/xcuitestlogs"))

    seen_urls: Set[str] = set()
    bodies: List[str] = []
    for idx, (kind, u) in enumerate(urls, 1):
        clean_u = u.split("#", 1)[0]
        if clean_u in seen_urls:
            continue
        seen_urls.add(clean_u)
        txt = _fetch_text_log(clean_u, user, key)
        if txt:
            clean = sanitize_text(txt, user, key)
            (dev_dir / f"{idx:02d}_{kind}.log").write_text(clean, encoding="utf-8")
            bodies.append(clean)
    return bodies


def _match_slot_for_device(dev_str: str, batch_slots: Sequence[Mapping[str, Any]]) -> Mapping[str, Any]:
    norm = re.sub(r"[^a-z0-9]+", "", dev_str.lower())
    for sl in batch_slots:
        cand = re.sub(r"[^a-z0-9]+", "", str(sl.get("resolved_device") or "").lower())
        if cand and (cand == norm or cand in norm or norm in cand):
            return sl
    dev_base = re.sub(r"[^a-z0-9]+", "", split_device_string(dev_str.replace(" (", "-").rstrip(")"))[0].lower())
    for sl in batch_slots:
        cand_base = re.sub(r"[^a-z0-9]+", "", split_device_string(str(sl.get("resolved_device") or ""))[0].lower())
        if cand_base and (cand_base == dev_base or cand_base in dev_base or dev_base in cand_base):
            return sl
    return batch_slots[0]


def execute_live_platform_benchmarks(
    *,
    platform: str,
    app_artifact: pathlib.Path,
    test_artifact: pathlib.Path,
    resolved_slots: Sequence[Mapping[str, Any]],
    output_dir: pathlib.Path,
    user: str,
    key: str,
    batch_size: int = MAX_CONCURRENT_SESSIONS,
) -> Tuple[List[Dict[str, Any]], List[Dict[str, Any]]]:
    """Upload binaries and run BrowserStack MoE offload sessions sequentially in batches <= 2."""
    plat = platform.strip().lower()
    if plat not in ("android", "ios"):
        raise ValueError(f"Unsupported platform: {platform}")
    step = max(1, min(int(batch_size), MAX_CONCURRENT_SESSIONS))
    api_base = ESPRESSO_API if plat == "android" else XCUITEST_API

    runnable = [s for s in resolved_slots if s.get("platform") == plat and s.get("resolved_device")]
    if not runnable:
        return [], []

    app_url = _upload_bs_file(api_base, "app", app_artifact, "app_url", user, key)
    suite_url = _upload_bs_file(api_base, "test-suite", test_artifact, "test_suite_url", user, key)

    builds_meta: List[Dict[str, Any]] = []
    records: List[Dict[str, Any]] = []

    for b_idx, start in enumerate(range(0, len(runnable), step), 1):
        batch_slots = runnable[start : start + step]
        batch_devs = [str(s["resolved_device"]) for s in batch_slots]
        payload: Dict[str, Any] = {
            "app": app_url,
            "testSuite": suite_url,
            "devices": batch_devs,
            "deviceLogs": True,
            "video": False,
            "networkLogs": False,
            "project": f"Selfware-v0.9.17-Qwen4MoEOffload-{plat.upper()}",
            "buildTag": f"qwen4-moe-{plat}-b{b_idx}",
        }
        if plat == "android":
            payload["class"] = list(ANDROID_TEST_CLASSES)
        else:
            payload["only-testing"] = list(IOS_ONLY_TESTING)

        print(f"[launch] {plat} batch {b_idx}: {batch_devs}", flush=True)
        code, body = _curl_call("POST", f"{api_base}/build", user, key, json_body=payload, timeout=120)
        resp = json.loads(body) if body.strip() else {}
        build_id = resp.get("build_id")
        if code not in (200, 201) or not build_id:
            err_msg = sanitize_text(body, user, key)[:400]
            builds_meta.append(
                {
                    "batch": b_idx,
                    "platform": plat,
                    "build_id": None,
                    "status": "launch_failed",
                    "devices": batch_devs,
                    "error": f"HTTP {code}: {err_msg}",
                }
            )
            for sl in batch_slots:
                records.append(
                    extract_device_record(
                        slot=sl,
                        device_key=str(sl["resolved_device"]),
                        build_id=None,
                        session_id=None,
                        dashboard_url=None,
                        session_status="launch_failed",
                        testcases_passed=0,
                        testcases_total=0,
                        parsed_logs={},
                    )
                )
            continue

        dash_url = f"https://app-automate.browserstack.com/dashboard/v2/builds/{build_id}"
        print(f"[poll]   {plat} batch {b_idx} build_id={build_id}", flush=True)
        t0 = time.time()
        build_json: Dict[str, Any] = {}
        while True:
            time.sleep(10)
            _, bs_body = _curl_call("GET", f"{api_base}/builds/{build_id}", user, key, timeout=60)
            build_json = json.loads(bs_body) if bs_body.strip() else {}
            st = str(build_json.get("status", "")).lower()
            if st in ("passed", "failed", "error", "timedout", "done"):
                break
            if time.time() - t0 > 900:
                build_json["status"] = "timedout"
                break

        print(f"[done]   {plat} batch {b_idx} build_id={build_id} status={build_json.get('status')}", flush=True)
        builds_meta.append(
            {
                "batch": b_idx,
                "platform": plat,
                "build_id": build_id,
                "dashboard_url": dash_url,
                "status": build_json.get("status"),
                "devices": batch_devs,
            }
        )

        for sess in _extract_build_sessions(build_json):
            raw_dev = str(sess["device"])
            sid = str(sess["session_id"])
            matched_slot = _match_slot_for_device(raw_dev, batch_slots)
            dev_key = str(matched_slot.get("resolved_device") or raw_dev)
            dev_dir = output_dir / f"{plat}_{slugify(dev_key)}"
            dev_dir.mkdir(parents=True, exist_ok=True)

            cd, bd = _curl_call("GET", f"{api_base}/builds/{build_id}/sessions/{sid}", user, key, timeout=90)
            detail = json.loads(bd) if cd == 200 and bd.strip() else {}
            (dev_dir / "session_detail.json").write_text(
                sanitize_text(json.dumps(detail, indent=2), user, key) + "\n", encoding="utf-8"
            )

            tcs = _iter_session_testcases(detail)
            tc_pass = sum(1 for tc in tcs if str(tc.get("status", "")).lower() == "passed")
            sess_status = str(
                detail.get("status") or (sess.get("info") or {}).get("status") or build_json.get("status") or "unknown"
            ).lower()
            if sess_status == "done" and tcs:
                sess_status = "passed" if tc_pass == len(tcs) else "failed"

            log_bodies = _collect_session_logs(api_base, plat, build_id, sid, detail, tcs, dev_dir, user, key)
            parsed = parse_session_logs(log_bodies)
            rec = extract_device_record(
                slot=matched_slot,
                device_key=dev_key,
                build_id=build_id,
                session_id=sid,
                dashboard_url=dash_url,
                session_status=sess_status,
                testcases_passed=tc_pass,
                testcases_total=len(tcs),
                parsed_logs=parsed,
            )
            (dev_dir / "parsed_receipt.json").write_text(
                sanitize_text(json.dumps({"record": rec, "parsed_logs": parsed}, indent=2), user, key) + "\n",
                encoding="utf-8",
            )
            records.append(rec)

    return builds_meta, records


# ---------------------------------------------------------------------------
# Summary Aggregation, Honest Markdown Report & CLI
# ---------------------------------------------------------------------------


def build_summary(
    *,
    mode: str,
    resolved_slots: Sequence[Mapping[str, Any]],
    builds: Sequence[Mapping[str, Any]],
    records: Sequence[Mapping[str, Any]],
    catalog_source: Optional[str] = None,
    chart_meta: Optional[Mapping[str, Any]] = None,
) -> Dict[str, Any]:
    """Build honest structured summary JSON across all measured devices."""
    ts = dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    total = len(records)
    passing = sum(1 for r in records if str(r.get("session_status", "")).lower() == "passed")
    zero_egress = sum(1 for r in records if (r.get("egress") or {}).get("zero_egress_verified"))
    measured = sum(1 for r in records if r.get("receipt_present"))

    verdict_counts: Dict[str, int] = {v: 0 for v in VALID_VERDICTS}
    for r in records:
        v = str((r.get("feasibility") or {}).get("verdict") or "UNMEASURED")
        verdict_counts[v] = verdict_counts.get(v, 0) + 1

    trust_state = (
        "live_real_device_measured"
        if (mode == "live" and measured > 0 and measured == total)
        else ("live_partial_or_failed" if mode == "live" else "dry_run_plan_only")
    )

    return {
        "schema_version": SCHEMA_VERSION,
        "suite": SUITE_NAME,
        "model_target": MODEL_TARGET,
        "model_spec": {
            "weights_gib": QWEN4_WEIGHTS_GIB,
            "ple_ngram_gib": QWEN4_PLE_NGRAM_GIB,
            "combined_storage_gib": round(QWEN4_WEIGHTS_GIB + QWEN4_PLE_NGRAM_GIB, 2),
            "min_free_flash_gib": QWEN4_MIN_FLASH_GIB,
            "min_total_ram_gib": QWEN4_MIN_RAM_GIB,
            "experts_per_layer": 256,
            "active_experts_per_layer": 8,
            "layers": 40,
            "experts_per_token": 320,
            "slab_bytes": 262144,
        },
        "timestamp_utc": ts,
        "mode": mode,
        "trust_state": trust_state,
        "catalog_source": catalog_source,
        "concurrency_limit": MAX_CONCURRENT_SESSIONS,
        "devices_total": total,
        "devices_passing": passing,
        "devices_measured": measured,
        "devices_zero_egress_verified": zero_egress,
        "all_devices_zero_egress_verified": (total > 0 and zero_egress == total),
        "verdict_counts": verdict_counts,
        "chart": dict(chart_meta) if chart_meta else None,
        "device_resolution": list(resolved_slots),
        "builds": list(builds),
        "devices": list(records),
    }


def _fmt(val: Any, suffix: str = "", digits: int = 1) -> str:
    if isinstance(val, (int, float)) and not isinstance(val, bool):
        return f"{float(val):.{digits}f}{suffix}"
    return "n/a"


def render_markdown_report(summary: Mapping[str, Any]) -> str:
    """Render honest Markdown report answering where Qwen4-35B-A3B-IQ2_S makes sense on mobile."""
    vc = summary.get("verdict_counts") or {}
    lines: List[str] = [
        "# BrowserStack Real-Device Qwen4-35B-A3B-IQ2_S MoE Expert Offload/Onload Report",
        "",
        f"- **Model Target:** `{MODEL_TARGET}` (`12.47 GiB` weights + `20.27 GiB` SSD `--ple` n-gram = `32.74 GiB`; `8/256` active experts × `40` layers = `320` slabs / `80 MiB` per token)",
        f"- **Schema Version:** `{summary.get('schema_version')}`",
        f"- **Timestamp (UTC):** `{summary.get('timestamp_utc')}`",
        f"- **Mode / Trust State:** `{summary.get('mode')}` / `{summary.get('trust_state')}`",
        f"- **Devices Passing / Measured:** `{summary.get('devices_passing', 0)}/{summary.get('devices_total', 0)}` passing (`{summary.get('devices_measured', 0)}` receipts)",
        f"- **Strict 0 B Cloud Egress Verified:** `{summary.get('devices_zero_egress_verified', 0)}/{summary.get('devices_total', 0)}`",
        f"- **Feasibility Tally:** `LOCAL_MMAP_EXPERT_LRU_ELIGIBLE={vc.get('LOCAL_MMAP_EXPERT_LRU_ELIGIBLE', 0)}`, `LOCAL_STORAGE_BLOCKED_NEEDS_36GB_FLASH={vc.get('LOCAL_STORAGE_BLOCKED_NEEDS_36GB_FLASH', 0)}`, `PAIRED_LAN_REQUIRED={vc.get('PAIRED_LAN_REQUIRED', 0)}`",
        "",
    ]

    builds = summary.get("builds") or []
    if builds:
        lines.extend(
            [
                "## BrowserStack Build Manifest (`batch_size <= 2`)",
                "",
                "| Batch | Platform | Build ID | Status | Devices |",
                "|---:|---|---|---|---|",
            ]
        )
        for b in builds:
            lines.append(
                f"| {b.get('batch')} | {b.get('platform')} | `{b.get('build_id') or 'none'}` | "
                f"`{b.get('status')}` | {', '.join(b.get('devices') or [])} |"
            )
        lines.append("")

    devices = sorted(
        summary.get("devices") or [],
        key=lambda r: float((r.get("benchmarks") or {}).get("cold_io_mb_s") or -1.0),
        reverse=True,
    )
    if devices:
        lines.extend(
            [
                "## Real-Device Flash/MMAP Expert Offload, Memory Ceiling & Feasibility Matrix",
                "",
                "| Device | Platform / SoC | RAM / Ceiling | Free Flash | Cold I/O (MB/s / ms) | Cold MMAP (MB/s / ms) | Zipf LRU25 (hit / ms) | Zipf LRU50 (hit / ms) | `--ple` 6K (µs) | IQ2_S CPU (GB/s) | Proj tok/s (LRU50) | 0 B TX | Verdict |",
                "|---|---|---|---|---:|---:|---:|---:|---:|---:|---:|---|---|",
            ]
        )
        for r in devices:
            hw = r.get("hardware") or {}
            bm = r.get("benchmarks") or {}
            fs = r.get("feasibility") or {}
            eg = r.get("egress") or {}
            ram_s = f"{_fmt(hw.get('total_ram_gib'), ' GiB')}"
            if isinstance(hw.get("jetsam_avail_mb"), int):
                ram_s += f" / JetSam {hw['jetsam_avail_mb']}M"
            elif isinstance(hw.get("os_memory_ceiling_mb"), int):
                ram_s += f" / VM {hw['os_memory_ceiling_mb']}M (LMK {hw.get('lmk_threshold_mb') or 0}M)"
            fl_s = f"{_fmt(hw.get('free_flash_gib'), ' GiB')} / {_fmt(hw.get('total_flash_gib'), ' GiB', 0)}"
            cold_s = f"{_fmt(bm.get('cold_io_mb_s'), '', 0)} / {_fmt(bm.get('cold_io_ms_per_token'), 'ms')}"
            mmap_s = f"{_fmt(bm.get('cold_mmap_mb_s'), '', 0)} / {_fmt(bm.get('cold_mmap_ms_per_token'), 'ms')}"
            l25_s = f"{_fmt(bm.get('lru25_hit_rate_pct'), '%')} / {_fmt(bm.get('lru25_ms_per_token'), 'ms')}"
            l50_s = f"{_fmt(bm.get('lru50_hit_rate_pct'), '%')} / {_fmt(bm.get('lru50_ms_per_token'), 'ms')}"
            eg_s = "`0 B`" if eg.get("zero_egress_verified") else f"`{eg.get('cloud_egress_bytes')}`"
            lines.append(
                f"| {r.get('device_key')} | {r.get('platform')} / `{r.get('soc_model')}` | {ram_s} | {fl_s} | "
                f"{cold_s} | {mmap_s} | {l25_s} | {l50_s} | {_fmt(bm.get('ple_ngram_mean_us'))} | "
                f"{_fmt(bm.get('iq2_s_cpu_gb_s'), '', 2)} | {_fmt(bm.get('proj_tok_s_lru50'), '', 2)} | "
                f"{eg_s} | `{fs.get('verdict')}` |"
            )
        lines.extend(
            [
                "",
                "## Session IDs & Honest Placement Rationale",
                "",
                "| Device | Session ID | Flash Write+fsync (MB/s) | Page Size | Status | Verdict Reason |",
                "|---|---|---:|---:|---|---|",
            ]
        )
        for r in devices:
            hw = r.get("hardware") or {}
            bm = r.get("benchmarks") or {}
            fs = r.get("feasibility") or {}
            pg = hw.get("page_size_bytes")
            pg_s = f"{pg // 1024} KB" if isinstance(pg, int) and pg >= 1024 else "n/a"
            lines.append(
                f"| {r.get('device_key')} | `{r.get('session_id') or 'dry-run'}` | "
                f"{_fmt(bm.get('flash_write_fsync_mb_s'), '', 1)} | {pg_s} | "
                f"`{r.get('session_status')}` | {fs.get('verdict_reason') or '-'} |"
            )
        lines.append("")

    return "\n".join(lines).rstrip() + "\n"


def write_outputs(
    output_dir: pathlib.Path,
    summary: Dict[str, Any],
    *,
    user: str = "",
    key: str = "",
) -> Dict[str, pathlib.Path]:
    """Render PNG leaderboard chart and write sanitized summary.json + report.md."""
    output_dir.mkdir(parents=True, exist_ok=True)
    chart_path = output_dir / "browserstack_qwen4_moe_offload_leaderboard.png"
    chart_meta = render_leaderboard_png(
        summary.get("devices") or [],
        chart_path,
        mode=str(summary.get("mode") or "dry_run"),
        timestamp_utc=str(summary.get("timestamp_utc") or ""),
    )
    summary["chart"] = chart_meta

    summary_path = output_dir / "summary.json"
    report_path = output_dir / "report.md"
    summary_path.write_text(
        sanitize_text(json.dumps(summary, indent=2), user, key) + "\n", encoding="utf-8"
    )
    report_path.write_text(
        sanitize_text(render_markdown_report(summary), user, key), encoding="utf-8"
    )
    return {
        "summary_json": summary_path,
        "report_md": report_path,
        "leaderboard_png": chart_path,
    }


def run_dry_run(
    *,
    output_dir: pathlib.Path,
    platforms: Sequence[str],
    devices_json_path: Optional[pathlib.Path] = None,
) -> Tuple[Dict[str, Any], Dict[str, pathlib.Path]]:
    """Run offline schema validation, slot resolution, and PNG renderer self-test."""
    catalog: Optional[List[CatalogDevice]] = None
    catalog_source = "unverified_dry_run_plan"
    if devices_json_path is not None and devices_json_path.is_file():
        catalog = parse_devices_catalog(json.loads(devices_json_path.read_text(encoding="utf-8")))
        catalog_source = str(devices_json_path)

    resolved = resolve_device_slots(
        TARGET_DEVICE_SLOTS,
        catalog,
        platforms=platforms,
        allow_unverified_plan=(catalog is None),
    )
    records = [
        extract_device_record(
            slot=sl,
            device_key=str(sl.get("resolved_device") or sl.get("requested_device")),
            build_id=None,
            session_id=None,
            dashboard_url=None,
            session_status="planned",
            testcases_passed=0,
            testcases_total=0,
            parsed_logs={},
        )
        for sl in resolved
    ]
    summary = build_summary(
        mode="dry_run",
        resolved_slots=resolved,
        builds=[],
        records=records,
        catalog_source=catalog_source,
    )
    paths = write_outputs(output_dir, summary)
    return summary, paths


def reparse_existing_live_dir(output_dir: pathlib.Path) -> Tuple[Dict[str, Any], Dict[str, pathlib.Path]]:
    """Re-parse saved per-device live logs offline and regenerate summary/report/PNG."""
    summary_in = json.loads((output_dir / "summary.json").read_text(encoding="utf-8"))
    slot_by_id = {s["slot_id"]: s for s in (summary_in.get("device_resolution") or []) if isinstance(s, dict)}
    new_records: List[Dict[str, Any]] = []
    for old_rec in summary_in.get("devices") or []:
        plat = str(old_rec.get("platform") or "android")
        dev_key = str(old_rec.get("device_key") or "")
        dev_dir = output_dir / f"{plat}_{slugify(dev_key)}"
        log_bodies = [
            lp.read_text(encoding="utf-8", errors="replace")
            for lp in sorted(dev_dir.glob("*.log"))
            if lp.is_file()
        ]
        parsed = parse_session_logs(log_bodies)
        slot_meta = slot_by_id.get(old_rec.get("slot_id"), old_rec)
        rec = extract_device_record(
            slot=slot_meta,
            device_key=dev_key,
            build_id=old_rec.get("build_id"),
            session_id=old_rec.get("session_id"),
            dashboard_url=old_rec.get("dashboard_url"),
            session_status=str(old_rec.get("session_status") or "unknown"),
            testcases_passed=int(old_rec.get("testcases_passed") or 0),
            testcases_total=int(old_rec.get("testcases_total") or 0),
            parsed_logs=parsed,
        )
        if dev_dir.is_dir():
            (dev_dir / "parsed_receipt.json").write_text(
                json.dumps({"record": rec, "parsed_logs": parsed}, indent=2) + "\n", encoding="utf-8"
            )
        new_records.append(rec)

    summary = build_summary(
        mode=str(summary_in.get("mode") or "live"),
        resolved_slots=summary_in.get("device_resolution") or [],
        builds=summary_in.get("builds") or [],
        records=new_records,
        catalog_source=summary_in.get("catalog_source"),
    )
    if summary_in.get("timestamp_utc"):
        summary["timestamp_utc"] = summary_in["timestamp_utc"]
    paths = write_outputs(output_dir, summary)
    return summary, paths


def parse_args(argv: Optional[Sequence[str]] = None) -> argparse.Namespace:
    p = argparse.ArgumentParser(
        description="BrowserStack Real-Device Qwen4-35B-A3B-IQ2_S MoE Offload/Onload Benchmarker"
    )
    mode_grp = p.add_mutually_exclusive_group(required=True)
    mode_grp.add_argument("--dry-run", action="store_true", help="Emit dry-run plan and PNG offline")
    mode_grp.add_argument("--execute-live", action="store_true", help="Run live BrowserStack tests (batch<=2)")
    mode_grp.add_argument("--reparse-dir", type=pathlib.Path, default=None, help="Re-parse saved live logs offline")
    p.add_argument("--output-dir", type=pathlib.Path, default=DEFAULT_OUTPUT_DIR)
    p.add_argument("--platforms", nargs="+", choices=["android", "ios"], default=["android", "ios"])
    p.add_argument("--batch-size", type=int, default=MAX_CONCURRENT_SESSIONS, help="Max concurrent sessions (<=2)")
    p.add_argument("--android-apk", type=pathlib.Path, default=DEFAULT_ANDROID_APK)
    p.add_argument("--android-test-apk", type=pathlib.Path, default=DEFAULT_ANDROID_TEST_APK)
    p.add_argument("--ios-ipa", type=pathlib.Path, default=DEFAULT_IOS_IPA)
    p.add_argument("--ios-runner-zip", type=pathlib.Path, default=DEFAULT_IOS_RUNNER_ZIP)
    p.add_argument("--mcp-config", type=pathlib.Path, default=DEFAULT_MCP_CONFIG_PATH)
    p.add_argument("--devices-json", type=pathlib.Path, default=None)
    return p.parse_args(argv)


def main(argv: Optional[Sequence[str]] = None) -> int:
    args = parse_args(argv)
    if args.batch_size < 1 or args.batch_size > MAX_CONCURRENT_SESSIONS:
        raise ValueError(f"--batch-size must be in 1..{MAX_CONCURRENT_SESSIONS}, got {args.batch_size}")

    if args.reparse_dir is not None:
        summary, paths = reparse_existing_live_dir(args.reparse_dir)
        print(json.dumps({"mode": summary["mode"], "trust_state": summary["trust_state"], "devices_passing": summary["devices_passing"], "devices_total": summary["devices_total"], "outputs": {k: str(v) for k, v in paths.items()}}, indent=2))
        return 0

    if args.dry_run:
        summary, paths = run_dry_run(output_dir=args.output_dir, platforms=args.platforms, devices_json_path=args.devices_json)
        print(json.dumps({"mode": summary["mode"], "trust_state": summary["trust_state"], "devices_total": summary["devices_total"], "outputs": {k: str(v) for k, v in paths.items()}}, indent=2))
        return 0

    user, key = load_browserstack_credentials(mcp_config_path=args.mcp_config)
    catalog, catalog_source = fetch_live_device_catalog(user, key)
    resolved = resolve_device_slots(TARGET_DEVICE_SLOTS, catalog, platforms=args.platforms)

    all_builds: List[Dict[str, Any]] = []
    all_records: List[Dict[str, Any]] = []

    if "android" in args.platforms:
        b_and, r_and = execute_live_platform_benchmarks(
            platform="android",
            app_artifact=args.android_apk,
            test_artifact=args.android_test_apk,
            resolved_slots=resolved,
            output_dir=args.output_dir,
            user=user,
            key=key,
            batch_size=args.batch_size,
        )
        all_builds.extend(b_and)
        all_records.extend(r_and)

    if "ios" in args.platforms:
        b_ios, r_ios = execute_live_platform_benchmarks(
            platform="ios",
            app_artifact=args.ios_ipa,
            test_artifact=args.ios_runner_zip,
            resolved_slots=resolved,
            output_dir=args.output_dir,
            user=user,
            key=key,
            batch_size=args.batch_size,
        )
        all_builds.extend(b_ios)
        all_records.extend(r_ios)

    summary = build_summary(
        mode="live",
        resolved_slots=resolved,
        builds=all_builds,
        records=all_records,
        catalog_source=catalog_source,
    )
    paths = write_outputs(args.output_dir, summary, user=user, key=key)
    print(
        sanitize_text(
            json.dumps(
                {
                    "mode": summary["mode"],
                    "trust_state": summary["trust_state"],
                    "devices_passing": summary["devices_passing"],
                    "devices_measured": summary["devices_measured"],
                    "devices_total": summary["devices_total"],
                    "devices_zero_egress_verified": summary["devices_zero_egress_verified"],
                    "verdict_counts": summary["verdict_counts"],
                    "outputs": {k: str(v) for k, v in paths.items()},
                },
                indent=2,
            ),
            user,
            key,
        )
    )
    return 0 if (summary["devices_passing"] == summary["devices_total"] and summary["devices_total"] > 0) else 1


if __name__ == "__main__":
    raise SystemExit(main())
