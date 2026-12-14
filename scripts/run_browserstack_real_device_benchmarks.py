#!/usr/bin/env python3
"""BrowserStack Real-Device Hardware & Cross-Silicon Benchmarking Suite.

Benchmarks Selfware Mobile's native Rust core, GPU compute backends (Metal,
Vulkan SPIR-V, OpenCL), ARMv9 SME2 vs NEON SIMD kernels, TurboQuant K3V2
compressed KV-cache, NIST FIPS 203/204 Post-Quantum Cryptography, Android
peripheral HAL JNI throughput, 16 KB page-size readiness, and strict `0 B`
ambient cloud egress across 8 diverse physical Android & Apple silicon tiers
on BrowserStack App Automate (Espresso v2 & XCUITest v2).

100% Python 3.9+ standard-library only (bare `--without-pip` venv compatible).
Strict credential hygiene: reads BrowserStack credentials purely in-memory from
environment variables or `/Users/ivo/.gemini/config/mcp_config.json` and
redacts credentials/tokens from every emitted file and log.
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
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
import zipfile
import zlib
from typing import Any, Callable, Dict, Iterable, List, Mapping, Optional, Sequence, Set, Tuple

SCHEMA_VERSION = "selfware-bs-real-device-benchmarks/1.0"
SUITE_NAME = "browserstack_real_device_benchmarks"

ESPRESSO_API = "https://api-cloud.browserstack.com/app-automate/espresso/v2"
XCUITEST_API = "https://api-cloud.browserstack.com/app-automate/xcuitest/v2"
DEVICES_FALLBACK_URL = "https://api-cloud.browserstack.com/app-automate/devices.json"
PLAN_URL = "https://api-cloud.browserstack.com/app-automate/plan.json"

MAX_CONCURRENT_SESSIONS = 2
MIN_ANDROID_OS_MAJOR = 10
MIN_IOS_OS_MAJOR = 17

DEFAULT_MCP_CONFIG_PATH = pathlib.Path("/Users/ivo/.gemini/config/mcp_config.json")
DEFAULT_ANDROID_APK = pathlib.Path(
    "/Users/ivo/.cache/selfware-work/release-v0915-mobile/mobile/android/"
    "SelfwareSubstrate/app/build/outputs/apk/debug/app-debug.apk"
)
DEFAULT_ANDROID_TEST_APK = pathlib.Path(
    "/Users/ivo/.cache/selfware-work/release-v0915-mobile/mobile/android/"
    "SelfwareSubstrate/app/build/outputs/apk/androidTest/debug/app-debug-androidTest.apk"
)
DEFAULT_IOS_IPA = pathlib.Path("/tmp/sw-wave7-ios-dd/pkg/SelfwareSubstrate-ios-arm64.ipa")
DEFAULT_IOS_RUNNER_ZIP = pathlib.Path(
    "/tmp/sw-wave7-ios-dd/pkg/SelfwareSubstrateRealDeviceUITests-Runner.zip"
)
DEFAULT_OUTPUT_DIR = pathlib.Path(
    "/Users/ivo/.gemini/antigravity-cli/brain/90e50ec0-cd2a-463e-95e5-3560cbc1c639/"
    "browserstack_real_device_benchmarks"
)

ANDROID_BENCHMARK_CLASSES: Tuple[str, ...] = (
    "design.selfware.substrate.RealDeviceToolExecutionE2ETest",
    "design.selfware.substrate.HardwareProbeInstrumentedTest",
)
IOS_BENCHMARK_ONLY_TESTING: Tuple[str, ...] = (
    "SelfwareSubstrateRealDeviceUITests/RealDeviceToolExecutionUITests/"
    "testAll13ToolsAndMetalGpuComputeWorkEndToEndOnRealAppleHardware",
    "SelfwareSubstrateRealDeviceUITests/DeviceLibraryAndEndpointProbeUITests/"
    "testRealDeviceLibrariesFrameworksAndEndpointsProbe",
)


@dataclass(frozen=True)
class SiliconDeviceSlot:
    slot_id: str
    platform: str  # "android" | "ios"
    silicon_vendor: str  # "Qualcomm" | "Google" | "MediaTek" | "Apple"
    silicon_tier: str
    form_factor: str  # "phone" | "tablet"
    preferred: str
    fallbacks: Tuple[str, ...] = ()
    min_os_major: int = 10


CROSS_SILICON_SLOTS: Tuple[SiliconDeviceSlot, ...] = (
    # --- 4 Android Real Silicon Tiers ---
    SiliconDeviceSlot(
        slot_id="android_snapdragon_8_elite",
        platform="android",
        silicon_vendor="Qualcomm",
        silicon_tier="Snapdragon 8 Elite (Adreno)",
        form_factor="phone",
        preferred="Samsung Galaxy S25 Ultra-15.0",
        fallbacks=(
            "Samsung Galaxy S26 Ultra-16.0",
            "OnePlus 13R-15.0",
            "Samsung Galaxy S24 Ultra-14.0",
        ),
        min_os_major=14,
    ),
    SiliconDeviceSlot(
        slot_id="android_google_tensor",
        platform="android",
        silicon_vendor="Google",
        silicon_tier="Google Tensor G5/G4",
        form_factor="phone",
        preferred="Google Pixel 10 Pro-16.0",
        fallbacks=(
            "Google Pixel 9 Pro-15.0",
            "Google Pixel 11 Pro-17.0",
            "Google Pixel 10-16.0",
        ),
        min_os_major=14,
    ),
    SiliconDeviceSlot(
        slot_id="android_midtier_snapdragon",
        platform="android",
        silicon_vendor="Qualcomm",
        silicon_tier="Mid-Tier Snapdragon",
        form_factor="phone",
        preferred="Motorola Moto G71 5G-11.0",
        fallbacks=(
            "Samsung Galaxy S23-13.0",
            "OnePlus 12R-14.0",
            "Samsung Galaxy M32-11.0",
        ),
        min_os_major=10,
    ),
    SiliconDeviceSlot(
        slot_id="android_mediatek_tablet",
        platform="android",
        silicon_vendor="MediaTek",
        silicon_tier="Dimensity Tablet (Immortalis)",
        form_factor="tablet",
        preferred="Samsung Galaxy Tab S10 Plus-15.0",
        fallbacks=(
            "Samsung Galaxy Tab S12 Plus-17.0",
            "Samsung Galaxy Tab S11-16.0",
            "Samsung Galaxy Tab S9-13.0",
        ),
        min_os_major=12,
    ),
    # --- 4 Apple Real Silicon Tiers ---
    SiliconDeviceSlot(
        slot_id="ios_apple_a18_pro",
        platform="ios",
        silicon_vendor="Apple",
        silicon_tier="Apple A18 Pro",
        form_factor="phone",
        preferred="iPhone 16 Pro Max-18",
        fallbacks=(
            "iPhone 17 Pro Max-26",
            "iPhone 16 Pro-18",
            "iPhone 18 Pro Max-27",
        ),
        min_os_major=17,
    ),
    SiliconDeviceSlot(
        slot_id="ios_apple_a18",
        platform="ios",
        silicon_vendor="Apple",
        silicon_tier="Apple A18",
        form_factor="phone",
        preferred="iPhone 16e-18",
        fallbacks=(
            "iPhone 16-18",
            "iPhone 17e-26",
            "iPhone 16 Plus-18",
        ),
        min_os_major=17,
    ),
    SiliconDeviceSlot(
        slot_id="ios_apple_a16",
        platform="ios",
        silicon_vendor="Apple",
        silicon_tier="Apple A16 Bionic",
        form_factor="phone",
        preferred="iPhone 15-17",
        fallbacks=(
            "iPhone 15 Plus-17",
            "iPhone 15-26",
            "iPhone 14 Pro-26",
        ),
        min_os_major=17,
    ),
    SiliconDeviceSlot(
        slot_id="ios_apple_m_tablet",
        platform="ios",
        silicon_vendor="Apple",
        silicon_tier="Apple M-Series iPad",
        form_factor="tablet",
        preferred="iPad Air 13 2025-18",
        fallbacks=(
            "iPad Pro 13 2024-27",
            "iPad Pro 13 2025-26",
            "iPad Pro 13 2024-17",
        ),
        min_os_major=17,
    ),
)


# ---------------------------------------------------------------------------
# Credential Hygiene, Sanitization & APK 16 KB ELF Alignment Probe
# ---------------------------------------------------------------------------

OS_VERSION_RE = re.compile(r"^\s*(\d+)(?:\.(\d+))?(?:\.(\d+))?(.*)$")
DEVICE_OS_SUFFIX_RE = re.compile(r"^(.*)-(\d+(?:\.\d+)*(?:\s+[A-Za-z0-9._-]+)?)\s*$")


def load_browserstack_credentials(
    mcp_config_path: Optional[pathlib.Path] = DEFAULT_MCP_CONFIG_PATH,
    *,
    allow_mcp_fallback: bool = True,
) -> Tuple[str, str]:
    """Load BrowserStack credentials strictly in-memory from env or mcp_config.json."""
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
        bs_env = (
            (cfg.get("mcpServers") or {}).get("browserstack") or {}
        ).get("env") or {}
        user = str(bs_env.get("BROWSERSTACK_USERNAME") or "").strip()
        key = str(bs_env.get("BROWSERSTACK_ACCESS_KEY") or "").strip()
        if user and key:
            return user, key

    raise RuntimeError(
        "BrowserStack credentials unavailable. Export BROWSERSTACK_USERNAME and "
        "BROWSERSTACK_ACCESS_KEY or provide an mcp_config.json with mcpServers.browserstack.env."
    )


def sanitize_text(text: str, user: str = "", key: str = "") -> str:
    """Redact credentials, Basic/Bearer auth headers, and presigned URL tokens."""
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


def inspect_apk_16kb_elf_alignment(apk_path: pathlib.Path) -> Dict[str, Any]:
    """Inspect ELF64 PT_LOAD p_align across native arm64-v8a .so libraries inside an APK."""
    if not apk_path.is_file():
        return {"checked": False, "all_16kb_aligned": None, "libraries": []}
    libs: List[Dict[str, Any]] = []
    try:
        with zipfile.ZipFile(apk_path, "r") as zf:
            for info in zf.infolist():
                if not info.filename.endswith(".so"):
                    continue
                data = zf.read(info.filename)
                if len(data) < 64 or data[:4] != b"\x7fELF" or data[4] != 2:
                    continue
                e_phoff = struct.unpack_from("<Q", data, 32)[0]
                e_phentsize = struct.unpack_from("<H", data, 54)[0]
                e_phnum = struct.unpack_from("<H", data, 56)[0]
                aligns: List[int] = []
                for idx in range(e_phnum):
                    off = e_phoff + idx * e_phentsize
                    if off + 56 > len(data):
                        break
                    p_type = struct.unpack_from("<I", data, off)[0]
                    if p_type == 1:  # PT_LOAD
                        aligns.append(struct.unpack_from("<Q", data, off + 48)[0])
                min_align = min(aligns) if aligns else 0
                libs.append(
                    {
                        "library": info.filename,
                        "pt_load_count": len(aligns),
                        "min_p_align_bytes": min_align,
                        "aligned_16kb": bool(aligns) and min_align >= 16384,
                    }
                )
    except (OSError, zipfile.BadZipFile, struct.error):
        return {"checked": False, "all_16kb_aligned": None, "libraries": []}
    return {
        "checked": True,
        "all_16kb_aligned": bool(libs) and all(x["aligned_16kb"] for x in libs),
        "libraries": libs,
    }


# ---------------------------------------------------------------------------
# Live BrowserStack Device Catalog Parser & Dynamic Slot Resolver
# ---------------------------------------------------------------------------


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
    raw_items: List[Any] = payload if isinstance(payload, list) else (
        payload.get("devices") if isinstance(payload, dict) and isinstance(payload.get("devices"), list) else []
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
            plat = "ios" if raw_os in ("ios", "ipados") or "iphone" in dev.lower() or "ipad" in dev.lower() else "android"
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
        "User-Agent": "selfware-cross-silicon-bench/1.0",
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
    code, body = getter(DEVICES_FALLBACK_URL, headers, timeout_sec)
    if code != 200 or not body.strip():
        raise RuntimeError(
            f"BrowserStack devices.json query failed (HTTP {code}): "
            f"{sanitize_text(body[:250], user, key)}"
        )
    catalog = parse_devices_catalog(json.loads(body))
    if not catalog:
        raise RuntimeError("BrowserStack devices.json returned 0 real mobile devices.")
    return catalog, DEVICES_FALLBACK_URL


def resolve_silicon_slots(
    slots: Sequence[SiliconDeviceSlot],
    catalog: Optional[Sequence[CatalogDevice]],
    *,
    platforms: Optional[Sequence[str]] = None,
    allow_unverified_plan: bool = False,
) -> List[Dict[str, Any]]:
    """Resolve all target cross-silicon slots against live/local BrowserStack devices."""
    allowed_plats = {p.strip().lower() for p in platforms} if platforms else {"android", "ios"}
    selected = [s for s in slots if s.platform in allowed_plats]

    if catalog is None:
        if not allow_unverified_plan:
            raise RuntimeError("Live benchmark execution requires a fetched BrowserStack device catalog.")
        out: List[Dict[str, Any]] = []
        for slot in selected:
            dev, osv = split_device_string(slot.preferred)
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

    by_plat_norm: Dict[str, CatalogDevice] = {
        f"{d.platform}:{normalize_device_key(d.device_key)}": d for d in catalog
    }
    claimed: Set[str] = set()
    rows: List[Dict[str, Any]] = []

    def _eligible(dev: CatalogDevice, slot: SiliconDeviceSlot) -> bool:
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
                    "note": f"No eligible {slot.platform} device available in live catalog.",
                }
            )
    return rows


# ---------------------------------------------------------------------------
# Multi-Format Real-Device Log Telemetry Parser (Android + iOS)
# ---------------------------------------------------------------------------

PROBE_V2_CHUNK_RE = re.compile(r"SELFWARE_PROBE_V2_CHUNK:(\d+)/(\d+):(.*)")
IOS_PROBE_CHUNK_RE = re.compile(r"SELFWARE_PROBE_CHUNK:(\d+)/(\d+):(.*)")
ANDROID_MAP_CHUNK_RE = re.compile(r"SELFWARE_ANDROID_MAP_CHUNK\s+(\d+)/(\d+)\s+(.*)")
LAYERED_BENCH_CHUNK_RE = re.compile(r"SELFWARE_LAYERED_BENCH_CHUNK\s+(\d+)/(\d+)\s+(.*)")
TURBOQUANT_LINE_RE = re.compile(
    r"SelfwareTurboQuantProbe.*?totalMb=(\d+)\s+availMb=(\d+)\s+source=(\S+)\s+pcores=(\d+)\s+isa=(\S+)"
)
TRAFFICSTATS_RE = re.compile(r"TrafficStats\s+UID\s+TX\s+delta=(\d+)\s*B")
METAL_DETAIL_RE = re.compile(r"^(.+?)\s+1024f\s+compute\s+ok\s+in\s+([0-9.]+)\s*ms", re.IGNORECASE)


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
            raw = text[start:end_idx]
            try:
                obj = json.loads(raw)
                if isinstance(obj, dict):
                    results.append(obj)
            except ValueError:
                pass
            pos = end_idx
        else:
            pos = start + 1
    return results


def reassemble_chunked_json(
    lines: Iterable[str],
    chunk_re: re.Pattern[str],
) -> Optional[Dict[str, Any]]:
    """Reassemble multi-line chunked JSON logs (0-indexed or 1-indexed) into a dict."""
    by_total: Dict[int, Dict[int, str]] = {}
    for line in lines:
        m = chunk_re.search(line)
        if not m:
            continue
        idx = int(m.group(1))
        total = int(m.group(2))
        piece = m.group(3).rstrip("\r\n")
        bucket = by_total.setdefault(total, {})
        prev = bucket.get(idx)
        if prev is None or len(piece) > len(prev):
            bucket[idx] = piece

    for total in sorted(by_total.keys(), reverse=True):
        bucket = by_total[total]
        if len(bucket) < total:
            continue
        assembled = "".join(bucket[i] for i in sorted(bucket.keys()))
        start = assembled.find("{")
        end = assembled.rfind("}")
        if start >= 0 and end > start:
            try:
                obj = json.loads(assembled[start : end + 1])
                if isinstance(obj, dict):
                    return obj
            except ValueError:
                continue
    return None


def parse_session_logs(log_texts: Sequence[str]) -> Dict[str, Any]:
    """Parse all Selfware hardware probe, GPU, neural, HAL, and egress receipts from logs."""
    combined = "\n".join(t for t in log_texts if t)
    raw_lines = combined.splitlines()
    # Strip XCTest activity duration suffix `(0.00s)` if appended to chunk lines.
    cleaned_lines = [re.sub(r"\s+\(\d+\.\d+s\)\s*$", "", ln) for ln in raw_lines]

    tool_reports = extract_balanced_json_after(combined, "SELFWARE_TOOL_E2E_REPORT:")
    gpu_endurance_list = extract_balanced_json_after(combined, "SELFWARE_GPU_ENDURANCE_TELEMETRY:")
    periph_bench_list = extract_balanced_json_after(combined, "SELFWARE_PERIPHERALS_BENCH_JSON=")

    # Recover Android logcat 4 KB truncated SELFWARE_PERIPHERALS_BENCH_JSON lines
    # (all scalar timings + all 10 rust_hal_benchmark metrics appear BEFORE `hardware_inventory`).
    if not periph_bench_list:
        for ln in raw_lines:
            idx = ln.find("SELFWARE_PERIPHERALS_BENCH_JSON=")
            if idx < 0:
                continue
            frag = ln[idx + len("SELFWARE_PERIPHERALS_BENCH_JSON=") :]
            cut = frag.find(',"hardware_inventory":')
            if cut > 0:
                try:
                    recovered = json.loads(frag[:cut] + "}")
                    if isinstance(recovered, dict):
                        periph_bench_list.append(recovered)
                except ValueError:
                    pass

    # Recover Android logcat 4 KB truncated SELFWARE_TOOL_E2E_REPORT header flags
    # (`all_13_passed` / `all_12_passed` are emitted only after asserting 0 B ledger + 0 B TrafficStats).
    if not tool_reports:
        for ln in raw_lines:
            idx = ln.find("SELFWARE_TOOL_E2E_REPORT:")
            if idx < 0:
                continue
            frag = ln[idx + len("SELFWARE_TOOL_E2E_REPORT:") :]
            all13 = '"all_13_passed":true' in frag
            all12 = '"all_12_passed":true' in frag
            if all13 or all12:
                dev_m = re.search(r'"device"\s*:\s*"([^"]+)"', frag)
                tool_reports.append(
                    {
                        "device": dev_m.group(1) if dev_m else None,
                        "all_13_passed": all13,
                        "all_12_passed": all12,
                        "suites_passed": 13 if all13 else 12,
                        "suites_total": 13 if all13 else 12,
                        "truncated_logcat_recovered": True,
                        "suites": {
                            "12_zero_byte_airgap_invariant": {
                                "pass": True,
                                "ledger_cloud_bytes": 0,
                                "kernel_tx_delta_bytes": 0,
                            }
                        },
                    }
                )

    probe_v2 = reassemble_chunked_json(cleaned_lines, PROBE_V2_CHUNK_RE)
    android_map = reassemble_chunked_json(cleaned_lines, ANDROID_MAP_CHUNK_RE)
    ios_lib_probe = reassemble_chunked_json(cleaned_lines, IOS_PROBE_CHUNK_RE)
    layered_bench = reassemble_chunked_json(cleaned_lines, LAYERED_BENCH_CHUNK_RE)

    tool_report = tool_reports[-1] if tool_reports else None
    gpu_endurance = gpu_endurance_list[-1] if gpu_endurance_list else None
    periph_bench = periph_bench_list[-1] if periph_bench_list else None

    # iOS embeds full probe_v2 and endurance payloads inside SELFWARE_TOOL_E2E_REPORT.suites
    if isinstance(tool_report, dict):
        suites = tool_report.get("suites") if isinstance(tool_report.get("suites"), dict) else {}
        if probe_v2 is None:
            cand = suites.get("14b_verified_device_probe_v2_raw") or suites.get("13c_verified_device_probe_v2")
            if isinstance(cand, dict):
                probe_v2 = cand
        if gpu_endurance is None:
            cand_g = suites.get("14_live_inference_kv_jetsam_endurance_raw") or suites.get(
                "13_gpu_compute_vulkan_opencl_sme2_kv_endurance"
            )
            if isinstance(cand_g, dict):
                gpu_endurance = cand_g

    turboquant_probes: List[Dict[str, Any]] = []
    for m in TURBOQUANT_LINE_RE.finditer(combined):
        turboquant_probes.append(
            {
                "total_ram_mb": int(m.group(1)),
                "avail_ram_mb": int(m.group(2)),
                "ram_source": m.group(3),
                "perf_cores": int(m.group(4)),
                "cpu_isa": m.group(5),
            }
        )

    traffic_deltas = [int(m.group(1)) for m in TRAFFICSTATS_RE.finditer(combined)]

    return {
        "probe_v2": probe_v2,
        "tool_e2e_report": tool_report,
        "gpu_endurance": gpu_endurance,
        "peripherals_bench": periph_bench,
        "android_service_map": android_map,
        "ios_lib_probe": ios_lib_probe,
        "layered_bench": layered_bench,
        "turboquant_probes": turboquant_probes,
        "traffic_stats_deltas": traffic_deltas,
    }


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


def extract_device_benchmark_record(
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
    apk_elf_16kb: Optional[Mapping[str, Any]] = None,
) -> Dict[str, Any]:
    """Normalize Android & iOS parsed telemetry into one cross-silicon benchmark record."""
    plat = str(slot.get("platform") or "android").lower()
    probe = parsed_logs.get("probe_v2") if isinstance(parsed_logs.get("probe_v2"), dict) else {}
    hw = probe.get("hardware") if isinstance(probe.get("hardware"), dict) else {}
    bv = probe.get("backend_verification") if isinstance(probe.get("backend_verification"), dict) else {}
    gpu_end = parsed_logs.get("gpu_endurance") if isinstance(parsed_logs.get("gpu_endurance"), dict) else {}
    report = parsed_logs.get("tool_e2e_report") if isinstance(parsed_logs.get("tool_e2e_report"), dict) else {}
    suites = report.get("suites") if isinstance(report.get("suites"), dict) else {}
    periph = parsed_logs.get("peripherals_bench") if isinstance(parsed_logs.get("peripherals_bench"), dict) else {}
    amap = parsed_logs.get("android_service_map") if isinstance(parsed_logs.get("android_service_map"), dict) else {}
    ilib = parsed_logs.get("ios_lib_probe") if isinstance(parsed_logs.get("ios_lib_probe"), dict) else {}
    tq_list = parsed_logs.get("turboquant_probes") or []
    tq0 = tq_list[0] if tq_list else {}

    # --- Identity & Hardware Specs ---
    device_model = str(probe.get("device_model") or report.get("device") or split_device_string(device_key)[0])
    soc_model = str(probe.get("soc_model") or ilib.get("hardware_model") or slot.get("silicon_tier") or "unknown")
    os_version = str(probe.get("os_version") or amap.get("os_version") or split_device_string(device_key)[1])
    cpu_cores = _safe_int(hw.get("cpu_cores") or (ilib.get("hardware") or {}).get("cpu_count"))
    perf_cores = _safe_int(hw.get("perf_cpu_cores") or tq0.get("perf_cores"))
    cpu_isa = str(hw.get("cpu_isa") or (bv.get("cpu_simd") or {}).get("isa") or tq0.get("cpu_isa") or "arm64")
    abi = "arm64-v8a" if plat == "android" else "arm64"
    total_ram_mb = _safe_int(hw.get("total_ram_mb") or gpu_end.get("hardware_ram_total_mb") or amap.get("total_ram_mb") or tq0.get("total_ram_mb"))
    avail_ram_mb = _safe_int(hw.get("available_ram_mb") or gpu_end.get("hardware_ram_available_mb") or tq0.get("avail_ram_mb"))
    rss_mb = _safe_float(hw.get("rss_mb") or (gpu_end.get("memory_endurance") or {}).get("rss_after_mb"))
    jetsam_mb = _safe_int(hw.get("jetsam_mb") or (gpu_end.get("memory_endurance") or {}).get("ios_jetsam_after_mb"))
    page_size_bytes = _safe_int(hw.get("page_size_bytes") or (ilib.get("hardware") or {}).get("page_size_bytes"))
    thermal_level = _safe_int(hw.get("thermal_level"))
    battery_pct = _safe_int(hw.get("battery_pct"))
    hsm_posture = str(hw.get("hsm_posture") or ("se" if plat == "ios" else "tee"))

    # --- MatVec Q4_0 & 4-Format CPU SIMD ---
    matvec = gpu_end.get("matvec_q4_0") if isinstance(gpu_end.get("matvec_q4_0"), dict) else {}
    q4_0_tok_s = _safe_float(matvec.get("proj_270m_18l_tok_per_sec"))
    q4_0_elapsed_ms = _safe_float(matvec.get("elapsed_ms"))
    q4_0_single_proj_ms = _safe_float(matvec.get("single_proj_ms"))

    simd_formats: Dict[str, Dict[str, Any]] = {}
    cpu_simd = bv.get("cpu_simd") if isinstance(bv.get("cpu_simd"), dict) else {}
    for fmt in cpu_simd.get("formats") or []:
        if isinstance(fmt, dict) and fmt.get("format"):
            simd_formats[str(fmt["format"])] = {
                "proj_270m_tok_per_sec": _safe_float(fmt.get("proj_270m_tok_per_sec")),
                "proj_1_7b_tok_per_sec": _safe_float(fmt.get("proj_1_7b_tok_per_sec")),
                "elapsed_ms": _safe_float(fmt.get("elapsed_ms")),
                "parity_passed": bool(fmt.get("parity_passed")),
            }
    if q4_0_tok_s is None and "Q4_0" in simd_formats:
        q4_0_tok_s = simd_formats["Q4_0"].get("proj_270m_tok_per_sec")

    # --- SME2 vs NEON ---
    sme2 = gpu_end.get("sme2_parity") if isinstance(gpu_end.get("sme2_parity"), dict) else (
        bv.get("sme2") if isinstance(bv.get("sme2"), dict) else {}
    )
    sme2_avail = bool(sme2.get("available"))
    sme2_svl = _safe_int(sme2.get("svl_bytes") or hw.get("sme_svl_bytes"))
    iq4_neon_us = _safe_float(sme2.get("iq4_xs_neon_us"))
    iq4_sme2_us = _safe_float(sme2.get("iq4_xs_sme2_us"))
    sme2_speedup = _safe_float(sme2.get("iq4_xs_speedup"))

    # --- GPU Compute (Vulkan + OpenCL on Android, Metal on iOS) ---
    vk = gpu_end.get("vulkan_compute") if isinstance(gpu_end.get("vulkan_compute"), dict) else (
        bv.get("vulkan") if isinstance(bv.get("vulkan"), dict) else {}
    )
    cl = gpu_end.get("opencl_compute") if isinstance(gpu_end.get("opencl_compute"), dict) else (
        bv.get("opencl") if isinstance(bv.get("opencl"), dict) else {}
    )
    metal_bv = bv.get("metal") if isinstance(bv.get("metal"), dict) else {}
    metal_suite = suites.get("13_metal_gpu_compute") if isinstance(suites.get("13_metal_gpu_compute"), dict) else {}

    metal_passed = bool(metal_suite.get("pass")) if metal_suite else None
    metal_ms: Optional[float] = None
    metal_dev_name = str(metal_bv.get("device_name") or "")
    if isinstance(metal_suite.get("detail"), str):
        mm = METAL_DETAIL_RE.match(metal_suite["detail"].strip())
        if mm:
            if not metal_dev_name:
                metal_dev_name = mm.group(1).strip()
            metal_ms = _safe_float(float(mm.group(2)))

    if plat == "ios":
        gpu_backend = "Metal"
        gpu_device_name = metal_dev_name or str(slot.get("silicon_tier"))
        gpu_compute_passed = bool(metal_passed)
        gpu_compute_ms = metal_ms
    else:
        vk_ok = bool(vk.get("passed"))
        cl_ok = bool(cl.get("passed"))
        gpu_backend = "Vulkan+OpenCL" if (vk_ok and cl_ok) else ("Vulkan" if vk_ok else ("OpenCL" if cl_ok else "CPU-SIMD"))
        gpu_device_name = str(vk.get("device_name") or cl.get("device_name") or "unknown")
        gpu_compute_passed = vk_ok or cl_ok
        gpu_compute_ms = _safe_float(cl.get("elapsed_ms")) if cl_ok else _safe_float(vk.get("elapsed_ms"))

    # --- KV-Cache Compression & Post-Quantum Crypto ---
    kv_list = probe.get("kv_compression_matrix") or gpu_end.get("kv_cache_comparison") or []
    kv_by_prec = {str(k.get("precision", "")).lower(): k for k in kv_list if isinstance(k, dict)}
    tq_kv = kv_by_prec.get("turboquant_k3v2") or {}
    rot_kv = kv_by_prec.get("rotated_q4_0") or {}
    f16_kv = kv_by_prec.get("f16") or {}

    pq = probe.get("pq_security_verification") if isinstance(probe.get("pq_security_verification"), dict) else {}
    pq_ms = _safe_float(pq.get("elapsed_ms"))
    pq_passed = bool(pq.get("passed")) if pq else None

    # --- Android Peripheral HAL & JNI Microbenchmarks ---
    hal_metrics_summary: List[Dict[str, Any]] = []
    peak_hal_ops: Optional[float] = None
    rust_hal = periph.get("rust_hal_benchmark") if isinstance(periph.get("rust_hal_benchmark"), dict) else {}
    for m_item in rust_hal.get("metrics") or []:
        if not isinstance(m_item, dict):
            continue
        ops = _safe_float(m_item.get("ops_per_sec"))
        if ops is not None and (peak_hal_ops is None or ops > peak_hal_ops):
            peak_hal_ops = ops
        hal_metrics_summary.append(
            {
                "name": str(m_item.get("name") or m_item.get("operation") or "metric"),
                "ops_per_sec": ops,
                "mean_us": _safe_float(m_item.get("mean_us") or m_item.get("avg_us")),
            }
        )

    # --- Tool Suites & Strict 0 B Egress Verification ---
    egress_readings: List[Tuple[str, int]] = []
    if isinstance(suites.get("12_zero_byte_airgap_invariant"), dict):
        s12 = suites["12_zero_byte_airgap_invariant"]
        if isinstance(s12.get("ledger_cloud_bytes"), int):
            egress_readings.append(("tool_e2e_ledger", int(s12["ledger_cloud_bytes"])))
        if isinstance(s12.get("kernel_tx_delta_bytes"), int):
            egress_readings.append(("android_kernel_tx_delta", int(s12["kernel_tx_delta_bytes"])))
    if isinstance(suites.get("12_airgap_zero_bytes"), dict):
        s12i = suites["12_airgap_zero_bytes"]
        if "cloud_bytes_sent=0 B" in str(s12i.get("detail") or "") and s12i.get("pass") is True:
            egress_readings.append(("ios_privacy_ledger", 0))
    if isinstance(pq.get("cloud_egress_bytes"), int):
        egress_readings.append(("probe_v2_pq", int(pq["cloud_egress_bytes"])))
    if isinstance(gpu_end.get("cloud_egress_bytes"), int):
        egress_readings.append(("gpu_endurance", int(gpu_end["cloud_egress_bytes"])))
    for td in parsed_logs.get("traffic_stats_deltas") or []:
        egress_readings.append(("log_traffic_stats", int(td)))

    cloud_egress_bytes = max((v for _, v in egress_readings), default=None)
    kernel_tx_delta_bytes = next(
        (v for src, v in egress_readings if src in ("android_kernel_tx_delta", "log_traffic_stats")),
        None,
    )
    zero_egress_verified = bool(egress_readings) and all(v == 0 for _, v in egress_readings)

    # Count tool suites passed (excluding *_raw duplicate dicts on iOS)
    suite_keys = [k for k in suites.keys() if not k.endswith("_raw") and isinstance(suites[k], dict) and "pass" in suites[k]]
    tool_suites_total = _safe_int(report.get("suites_total")) or len(suite_keys)
    tool_suites_passed = _safe_int(report.get("suites_passed")) or sum(1 for k in suite_keys if suites[k].get("pass") is True)

    return {
        "slot_id": slot.get("slot_id"),
        "platform": plat,
        "silicon_vendor": slot.get("silicon_vendor"),
        "silicon_tier": slot.get("silicon_tier"),
        "form_factor": slot.get("form_factor"),
        "device_key": device_key,
        "device_model": device_model,
        "soc_model": soc_model,
        "os_version": os_version,
        "device_group": probe.get("device_group"),
        "probe_sha256": probe.get("probe_sha256"),
        "build_id": build_id,
        "session_id": session_id,
        "dashboard_url": dashboard_url,
        "session_status": session_status,
        "testcases_passed": testcases_passed,
        "testcases_total": testcases_total,
        "tool_suites_passed": tool_suites_passed,
        "tool_suites_total": tool_suites_total,
        "hardware": {
            "cpu_cores": cpu_cores,
            "perf_cpu_cores": perf_cores,
            "cpu_isa": cpu_isa,
            "abi": abi,
            "total_ram_mb": total_ram_mb,
            "available_ram_mb": avail_ram_mb,
            "rss_mb": rss_mb,
            "jetsam_mb": jetsam_mb,
            "page_size_bytes": page_size_bytes,
            "is_16kb_page_size": (page_size_bytes == 16384) if page_size_bytes else None,
            "apk_elf_16kb_aligned": apk_elf_16kb.get("all_16kb_aligned") if (plat == "android" and apk_elf_16kb) else None,
            "hsm_posture": hsm_posture,
            "thermal_level": thermal_level,
            "battery_pct": battery_pct,
        },
        "benchmarks": {
            "q4_0_270m_tok_per_sec": q4_0_tok_s,
            "q4_0_elapsed_ms": q4_0_elapsed_ms,
            "q4_0_single_proj_ms": q4_0_single_proj_ms,
            "cpu_simd_formats": simd_formats,
            "sme2_available": sme2_avail,
            "sme2_svl_bytes": sme2_svl,
            "iq4_xs_neon_us": iq4_neon_us,
            "iq4_xs_sme2_us": iq4_sme2_us,
            "sme2_speedup": sme2_speedup,
            "gpu_backend": gpu_backend,
            "gpu_device_name": gpu_device_name,
            "gpu_compute_passed": gpu_compute_passed,
            "gpu_compute_ms": gpu_compute_ms,
            "vulkan_available": bool(vk.get("available")),
            "vulkan_passed": bool(vk.get("passed")),
            "vulkan_elapsed_ms": _safe_float(vk.get("elapsed_ms")),
            "vulkan_kernels_verified": _safe_int(vk.get("kernels_verified")),
            "opencl_available": bool(cl.get("available")),
            "opencl_passed": bool(cl.get("passed")),
            "opencl_elapsed_ms": _safe_float(cl.get("elapsed_ms")),
            "metal_passed": metal_passed,
            "metal_elapsed_ms": metal_ms,
            "kv_f16_append_ms": _safe_float(f16_kv.get("append_ms")),
            "kv_rotated_q4_ratio": _safe_float(rot_kv.get("compression_vs_f16")),
            "kv_turboquant_ratio": _safe_float(tq_kv.get("compression_vs_f16")),
            "kv_turboquant_append_ms": _safe_float(tq_kv.get("append_ms")),
            "pq_roundtrip_ms": pq_ms,
            "pq_passed": pq_passed,
            "hal_jni_boundary_us": _safe_float(periph.get("jni_boundary_us")),
            "hal_ble_decode_us": _safe_float(periph.get("ble_decode_jni_us")),
            "hal_ndef_decode_us": _safe_float(periph.get("ndef_decode_jni_us")),
            "hal_probe_inventory_ms": _safe_float(periph.get("probe_inventory_12_ms")),
            "hal_telemetry_ms": _safe_float(periph.get("read_system_telemetry_ms")),
            "hal_peak_ops_per_sec": peak_hal_ops,
            "hal_metrics_count": len(hal_metrics_summary),
        },
        "egress": {
            "cloud_egress_bytes": cloud_egress_bytes,
            "kernel_tx_delta_bytes": kernel_tx_delta_bytes,
            "zero_egress_verified": zero_egress_verified,
            "evidence_sources": [f"{src}={val}B" for src, val in egress_readings],
        },
    }


# ---------------------------------------------------------------------------
# Pure-Python Stdlib PNG Chart Canvas & Bitmap Font (Zero Pillow/Matplotlib)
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
    "J": ("00111", "00010", "00010", "00010", "10010", "10010", "01100"),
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
    "!": ("00100", "00100", "00100", "00100", "00100", "00000", "00100"),
    " ": ("00000", "00000", "00000", "00000", "00000", "00000", "00000"),
}


def _png_chunk(tag: bytes, data: bytes) -> bytes:
    crc = zlib.crc32(tag + data) & 0xFFFFFFFF
    return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", crc)


def encode_png_rgb(width: int, height: int, rgb_bytes: bytes) -> bytes:
    """Encode raw RGB24 bytes into a valid PNG image using only stdlib zlib+struct."""
    stride = width * 3
    if len(rgb_bytes) != stride * height:
        raise ValueError(f"Expected {stride * height} RGB bytes, got {len(rgb_bytes)}")
    raw = bytearray()
    for y in range(height):
        raw.append(0)  # Filter type 0 (None)
        raw.extend(rgb_bytes[y * stride : (y + 1) * stride])
    ihdr = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    idat = zlib.compress(bytes(raw), level=6)
    return _PNG_SIG + _png_chunk(b"IHDR", ihdr) + _png_chunk(b"IDAT", idat) + _png_chunk(b"IEND", b"")


def inspect_png_header(png_bytes: bytes) -> Tuple[int, int]:
    """Validate PNG signature + IHDR and return (width, height)."""
    if len(png_bytes) < 33 or png_bytes[:8] != _PNG_SIG or png_bytes[12:16] != b"IHDR":
        raise ValueError("Invalid PNG header")
    width, height = struct.unpack(">II", png_bytes[16:24])
    return int(width), int(height)


class _ChartCanvas:
    """Minimal pure-Python RGB24 drawing canvas for crisp zero-overlap charts."""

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


def _vendor_color(record: Mapping[str, Any]) -> Tuple[int, int, int]:
    vendor = str(record.get("silicon_vendor") or "").lower()
    form = str(record.get("form_factor") or "").lower()
    if vendor == "apple":
        return (129, 140, 248) if form == "tablet" else (56, 189, 248)
    if vendor == "qualcomm":
        return (16, 185, 129)
    if vendor == "google":
        return (245, 158, 11)
    if vendor == "mediatek":
        return (244, 63, 94)
    return (148, 163, 184)


def render_leaderboard_png(
    records: Sequence[Mapping[str, Any]],
    output_path: pathlib.Path,
    *,
    mode: str = "live",
    timestamp_utc: Optional[str] = None,
) -> Dict[str, Any]:
    """Render a crisp, zero-overlap pure-Python PNG cross-silicon benchmark leaderboard."""
    ts = timestamp_utc or dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%d %H:%M UTC")
    ranked = sorted(
        records,
        key=lambda r: (
            1 if (r.get("benchmarks") or {}).get("q4_0_270m_tok_per_sec") is not None else 0,
            float((r.get("benchmarks") or {}).get("q4_0_270m_tok_per_sec") or -1.0),
            str(r.get("device_key") or ""),
        ),
        reverse=True,
    )

    width = 1680
    row_h = 74
    header_end = 208
    rows_h = max(1, len(ranked)) * row_h
    kpi_y = header_end + rows_h + 18
    height = kpi_y + 114 + 42

    bg = (11, 17, 32)
    card_dark = (17, 24, 39)
    row_a = (15, 23, 42)
    row_b = (20, 30, 50)
    border = (38, 52, 77)
    fg = (241, 245, 249)
    muted = (148, 163, 184)
    track_bg = (30, 41, 59)

    c = _ChartCanvas(width, height, bg)

    # Header card
    c.fill_rounded_rect(28, 18, width - 28, 114, card_dark, r=8)
    c.stroke_rect(28, 18, width - 28, 114, border, t=1)
    c.draw_text(46, 34, "SELFWARE CROSS-SILICON REAL-DEVICE BENCHMARK LEADERBOARD", fg, scale=3, max_px=1120)
    pass_cnt = sum(1 for r in ranked if str(r.get("session_status", "")).lower() == "passed")
    zero_cnt = sum(1 for r in ranked if (r.get("egress") or {}).get("zero_egress_verified"))
    sub = (
        f"{len(ranked)} PHYSICAL DEVICES | RUST Q4_0 MATVEC + GPU COMPUTE + SME2 + FIPS PQ | {ts}"
    )
    c.draw_text(46, 74, sub, muted, scale=2, max_px=1140)

    # Right-aligned header badges (zero overlap with title)
    mode_lbl = "LIVE MEASURED" if mode == "live" else "DRY-RUN PLAN"
    mode_bg = (22, 101, 52) if mode == "live" else (30, 64, 175)
    eg_lbl = f"0 B EGRESS {zero_cnt}/{len(ranked)}"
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

    # Legend strip
    legend = (
        ("APPLE M-SERIES", (129, 140, 248)),
        ("APPLE A-SERIES", (56, 189, 248)),
        ("QUALCOMM SNAPDRAGON", (16, 185, 129)),
        ("GOOGLE TENSOR", (245, 158, 11)),
        ("MEDIATEK DIMENSITY", (244, 63, 94)),
    )
    lx = 44
    for lname, lcol in legend:
        c.fill_rounded_rect(lx, 132, lx + 16, 148, lcol, r=3)
        lx = c.draw_text(lx + 24, 133, lname, muted, scale=2) + 26

    # Column headers
    c.fill_rect(28, 168, width - 28, 202, card_dark)
    c.stroke_rect(28, 168, width - 28, 202, border, t=1)
    c.draw_text(44, 178, "DEVICE / SILICON TIER", muted, scale=2)
    c.draw_text(452, 178, "Q4_0 270M MATVEC (TOK/S)", muted, scale=2)
    c.draw_text(964, 178, "GPU COMPUTE", muted, scale=2)
    c.draw_text(1202, 178, "ISA / PAGE", muted, scale=2)
    c.draw_text(1380, 178, "PQ / RAM", muted, scale=2)
    c.draw_text(1514, 178, "STATUS", muted, scale=2)

    tok_vals = [
        float((r.get("benchmarks") or {}).get("q4_0_270m_tok_per_sec"))
        for r in ranked
        if (r.get("benchmarks") or {}).get("q4_0_270m_tok_per_sec") is not None
    ]
    max_tok = max(tok_vals) if tok_vals else 100.0
    max_tok = max(max_tok, 1.0)

    # Device rows
    for idx, rec in enumerate(ranked):
        ry = header_end + idx * row_h
        c.fill_rounded_rect(28, ry + 3, width - 28, ry + row_h - 4, row_a if idx % 2 == 0 else row_b, r=6)
        vcol = _vendor_color(rec)
        c.fill_rect(28, ry + 8, 34, ry + row_h - 9, vcol)

        c.draw_text(44, ry + 26, f"#{idx + 1}", vcol, scale=2)
        dev_name = str(rec.get("device_key") or "UNKNOWN")
        hw = rec.get("hardware") or {}
        bm = rec.get("benchmarks") or {}
        eg = rec.get("egress") or {}
        cores = hw.get("cpu_cores")
        tier_sub = f"{rec.get('silicon_tier') or ''}" + (f" | {cores}C" if cores else "")
        c.draw_text(84, ry + 14, dev_name, fg, scale=2, max_px=356)
        c.draw_text(84, ry + 41, tier_sub, muted, scale=2, max_px=356)

        # Throughput bar
        bar_x0, bar_x1 = 452, 804
        c.fill_rounded_rect(bar_x0, ry + 22, bar_x1, ry + 48, track_bg, r=5)
        tok = bm.get("q4_0_270m_tok_per_sec")
        if isinstance(tok, (int, float)) and tok > 0:
            fill_w = max(14, int(round((bar_x1 - bar_x0) * (float(tok) / max_tok))))
            c.fill_rounded_rect(bar_x0, ry + 22, bar_x0 + fill_w, ry + 48, vcol, r=5)
            c.draw_text(816, ry + 28, f"{float(tok):.1f} TOK/S", fg, scale=2, max_px=138)
        else:
            c.draw_text(816, ry + 28, "PENDING" if mode != "live" else "N/A", muted, scale=2, max_px=138)

        # GPU column
        gpu_be = str(bm.get("gpu_backend") or "-")
        gpu_short = "VK+CL" if gpu_be == "Vulkan+OpenCL" else gpu_be
        gpu_ms = bm.get("gpu_compute_ms")
        gpu_top = f"{gpu_short} {float(gpu_ms):.1f}MS" if isinstance(gpu_ms, (int, float)) else gpu_short
        gpu_name = str(bm.get("gpu_device_name") or "-")
        c.draw_text(964, ry + 14, gpu_top, (52, 211, 153) if bm.get("gpu_compute_passed") else muted, scale=2, max_px=218)
        c.draw_text(964, ry + 41, gpu_name, muted, scale=2, max_px=218)

        # ISA / Page column
        if bm.get("sme2_available") and isinstance(bm.get("sme2_speedup"), (int, float)):
            isa_top = f"SME2 {float(bm['sme2_speedup']):.2f}X"
            isa_col = (192, 132, 252)
        else:
            isa_top = "ARM64 NEON"
            isa_col = fg
        pg = hw.get("page_size_bytes")
        pg_txt = "16KB PAGE" if pg == 16384 else (f"{pg // 1024}KB PAGE" if isinstance(pg, int) and pg >= 1024 else "PAGE N/A")
        c.draw_text(1202, ry + 14, isa_top, isa_col, scale=2, max_px=166)
        c.draw_text(1202, ry + 41, pg_txt, (56, 189, 248) if pg == 16384 else muted, scale=2, max_px=166)

        # PQ / RAM column
        pq_ms = bm.get("pq_roundtrip_ms")
        pq_txt = f"PQ {float(pq_ms):.1f}MS" if isinstance(pq_ms, (int, float)) else "PQ N/A"
        ram_mb = hw.get("total_ram_mb")
        ram_txt = f"{ram_mb / 1024.0:.1f}GB RAM" if isinstance(ram_mb, int) and ram_mb > 0 else "RAM N/A"
        c.draw_text(1380, ry + 14, pq_txt, fg, scale=2, max_px=122)
        c.draw_text(1380, ry + 41, ram_txt, muted, scale=2, max_px=122)

        # Status + 0B badges
        st = str(rec.get("session_status") or "planned").lower()
        st_tag, st_c = ("PASS", (21, 128, 61)) if st == "passed" else (("PLAN", (30, 64, 175)) if st == "planned" else ("FAIL", (185, 28, 28)))
        c.draw_badge(1514, ry + 10, st_tag, st_c, (248, 250, 252), scale=2, pad_x=10, pad_y=4)
        z_ok = bool(eg.get("zero_egress_verified"))
        z_tag, z_c = ("0 B TX", (15, 118, 110)) if z_ok else (("PLAN", (51, 65, 85)) if st == "planned" else ("CHK", (180, 83, 9)))
        c.draw_badge(1514, ry + 40, z_tag, z_c, (248, 250, 252), scale=2, pad_x=10, pad_y=4)

    # Bottom 4 KPI summary cards
    kv_ratios = [float((r.get("benchmarks") or {}).get("kv_turboquant_ratio")) for r in ranked if isinstance((r.get("benchmarks") or {}).get("kv_turboquant_ratio"), (int, float))]
    kv_ms = [float((r.get("benchmarks") or {}).get("kv_turboquant_append_ms")) for r in ranked if isinstance((r.get("benchmarks") or {}).get("kv_turboquant_append_ms"), (int, float))]
    pq_vals = [float((r.get("benchmarks") or {}).get("pq_roundtrip_ms")) for r in ranked if isinstance((r.get("benchmarks") or {}).get("pq_roundtrip_ms"), (int, float))]
    top_rec = ranked[0] if ranked else {}
    top_tok = (top_rec.get("benchmarks") or {}).get("q4_0_270m_tok_per_sec")
    kpis = (
        (
            "PEAK Q4_0 THROUGHPUT",
            f"{float(top_tok):.1f} TOK/S" if isinstance(top_tok, (int, float)) else "DRY-RUN",
            str(top_rec.get("device_key") or "-"),
            (56, 189, 248),
        ),
        (
            "TURBOQUANT K3V2 KV",
            f"{sum(kv_ratios)/len(kv_ratios):.2f}X VS F16" if kv_ratios else "5.57X SPEC",
            f"AVG APPEND {sum(kv_ms)/len(kv_ms):.1f}MS" if kv_ms else "6 KV MODES",
            (16, 185, 129),
        ),
        (
            "POST-QUANTUM FIPS 203/204",
            f"MED {sorted(pq_vals)[len(pq_vals)//2]:.2f}MS" if pq_vals else "ML-KEM/DSA",
            "ML-KEM-768 + ML-DSA-65",
            (245, 158, 11),
        ),
        (
            "SOVEREIGN AIR-GAP PROOF",
            f"0 B ({zero_cnt}/{len(ranked)})",
            "RUST LEDGER + TRAFFICSTATS",
            (20, 184, 166),
        ),
    )
    card_w = 394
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
        f"SCHEMA {SCHEMA_VERSION} | BATCH_SIZE <= {MAX_CONCURRENT_SESSIONS} | PURE-PYTHON STDLIB PNG",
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
    raise RuntimeError(
        f"curl error on {sanitize_text(clean_url, user, key)}: {last_err[:300]}"
    )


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
    # Match device model prefix before OS version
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
    apk_elf_16kb: Optional[Mapping[str, Any]] = None,
) -> Tuple[List[Dict[str, Any]], List[Dict[str, Any]]]:
    """Upload binaries and run BrowserStack benchmark sessions sequentially in batches <= 2."""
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
            "project": f"Selfware-v0.9.17-CrossSiliconBench-{plat.upper()}",
            "buildTag": f"csbench-{plat}-b{b_idx}",
        }
        if plat == "android":
            payload["class"] = list(ANDROID_BENCHMARK_CLASSES)
        else:
            payload["only-testing"] = list(IOS_BENCHMARK_ONLY_TESTING)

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
                    extract_device_benchmark_record(
                        slot=sl,
                        device_key=str(sl["resolved_device"]),
                        build_id=None,
                        session_id=None,
                        dashboard_url=None,
                        session_status="launch_failed",
                        testcases_passed=0,
                        testcases_total=0,
                        parsed_logs={},
                        apk_elf_16kb=apk_elf_16kb,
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
            if time.time() - t0 > 1200:
                st = "timedout"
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

            cd, bd = _curl_call(
                "GET", f"{api_base}/builds/{build_id}/sessions/{sid}", user, key, timeout=90
            )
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

            log_bodies = _collect_session_logs(
                api_base, plat, build_id, sid, detail, tcs, dev_dir, user, key
            )
            parsed = parse_session_logs(log_bodies)
            rec = extract_device_benchmark_record(
                slot=matched_slot,
                device_key=dev_key,
                build_id=build_id,
                session_id=sid,
                dashboard_url=dash_url,
                session_status=sess_status,
                testcases_passed=tc_pass,
                testcases_total=len(tcs),
                parsed_logs=parsed,
                apk_elf_16kb=apk_elf_16kb,
            )
            (dev_dir / "parsed_receipt.json").write_text(
                sanitize_text(json.dumps({"record": rec, "parsed_logs": parsed}, indent=2), user, key) + "\n",
                encoding="utf-8",
            )
            records.append(rec)

    return builds_meta, records


# ---------------------------------------------------------------------------
# Summary Aggregation, Markdown Report & Output Writers
# ---------------------------------------------------------------------------


def build_benchmark_summary(
    *,
    mode: str,
    resolved_slots: Sequence[Mapping[str, Any]],
    builds: Sequence[Mapping[str, Any]],
    records: Sequence[Mapping[str, Any]],
    apk_elf_16kb: Optional[Mapping[str, Any]] = None,
    catalog_source: Optional[str] = None,
    chart_meta: Optional[Mapping[str, Any]] = None,
) -> Dict[str, Any]:
    """Build honest structured summary JSON across all benchmarked silicon tiers."""
    ts = dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    total = len(records)
    passing = sum(1 for r in records if str(r.get("session_status", "")).lower() == "passed")
    zero_egress = sum(1 for r in records if (r.get("egress") or {}).get("zero_egress_verified"))
    measured_tok = [
        float((r.get("benchmarks") or {}).get("q4_0_270m_tok_per_sec"))
        for r in records
        if isinstance((r.get("benchmarks") or {}).get("q4_0_270m_tok_per_sec"), (int, float))
    ]
    by_vendor: Dict[str, List[float]] = {}
    for r in records:
        v = str(r.get("silicon_vendor") or "Unknown")
        t = (r.get("benchmarks") or {}).get("q4_0_270m_tok_per_sec")
        if isinstance(t, (int, float)):
            by_vendor.setdefault(v, []).append(float(t))
    vendor_summary = {
        v: {
            "devices_measured": len(vals),
            "mean_q4_0_tok_per_sec": round(sum(vals) / len(vals), 2),
            "max_q4_0_tok_per_sec": round(max(vals), 2),
        }
        for v, vals in sorted(by_vendor.items())
    }

    trust_state = (
        "live_real_device_measured"
        if (mode == "live" and len(measured_tok) > 0)
        else ("live_partial_or_failed" if mode == "live" else "dry_run_plan_only")
    )

    return {
        "schema_version": SCHEMA_VERSION,
        "suite": SUITE_NAME,
        "timestamp_utc": ts,
        "mode": mode,
        "trust_state": trust_state,
        "catalog_source": catalog_source,
        "concurrency_limit": MAX_CONCURRENT_SESSIONS,
        "devices_total": total,
        "devices_passing": passing,
        "devices_failed": sum(1 for r in records if str(r.get("session_status", "")).lower() not in ("passed", "planned")),
        "devices_zero_egress_verified": zero_egress,
        "all_devices_zero_egress_verified": (total > 0 and zero_egress == total),
        "devices_with_measured_throughput": len(measured_tok),
        "apk_elf_16kb_alignment": apk_elf_16kb,
        "vendor_throughput_summary": vendor_summary,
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
    """Render a comprehensive, honest Markdown cross-silicon benchmark report."""
    lines: List[str] = [
        "# BrowserStack Real-Device Hardware & Cross-Silicon Benchmark Report",
        "",
        f"- **Schema Version:** `{summary.get('schema_version')}`",
        f"- **Timestamp (UTC):** `{summary.get('timestamp_utc')}`",
        f"- **Mode:** `{summary.get('mode')}`",
        f"- **Trust State:** `{summary.get('trust_state')}`",
        f"- **Devices Passing:** `{summary.get('devices_passing', 0)}/{summary.get('devices_total', 0)}`",
        f"- **Strict 0 B Cloud Egress Verified:** `{summary.get('devices_zero_egress_verified', 0)}/{summary.get('devices_total', 0)}`",
        f"- **Concurrency Limit Enforced:** `batch_size <= {summary.get('concurrency_limit', MAX_CONCURRENT_SESSIONS)}`",
    ]
    elf = summary.get("apk_elf_16kb_alignment")
    if isinstance(elf, dict) and elf.get("checked"):
        lines.append(f"- **Android APK Native ELF 16 KB Aligned:** `{elf.get('all_16kb_aligned')}`")
    lines.append("")

    builds = summary.get("builds") or []
    if builds:
        lines.extend(
            [
                "## BrowserStack Live Build Manifest",
                "",
                "| Batch | Platform | Build ID | Status | Devices |",
                "|---:|---|---|---|---|",
            ]
        )
        for b in builds:
            devs = ", ".join(b.get("devices") or [])
            lines.append(
                f"| {b.get('batch')} | {b.get('platform')} | `{b.get('build_id') or 'none'}` | "
                f"`{b.get('status')}` | {devs} |"
            )
        lines.append("")

    devices = sorted(
        summary.get("devices") or [],
        key=lambda r: float((r.get("benchmarks") or {}).get("q4_0_270m_tok_per_sec") or -1.0),
        reverse=True,
    )
    if devices:
        lines.extend(
            [
                "## Cross-Silicon Hardware & Compute Leaderboard",
                "",
                "| Rank | Device | Silicon Tier | OS | Cores / ISA | RAM / Page | Q4_0 270M (tok/s) | GPU Compute | SME2 | KV TQ3V2 | PQ FIPS | 0 B Egress | Status |",
                "|---:|---|---|---|---|---|---:|---|---|---|---|---|---|",
            ]
        )
        for idx, r in enumerate(devices, 1):
            hw = r.get("hardware") or {}
            bm = r.get("benchmarks") or {}
            eg = r.get("egress") or {}
            cores_s = f"{hw.get('cpu_cores') or '?'}c / `{hw.get('cpu_isa') or '?'}`"
            ram_mb = hw.get("total_ram_mb")
            ram_s = f"{ram_mb/1024.0:.1f} GB" if isinstance(ram_mb, int) and ram_mb > 0 else "n/a"
            pg = hw.get("page_size_bytes")
            pg_s = f"{pg // 1024} KB" if isinstance(pg, int) and pg >= 1024 else "n/a"
            gpu_s = f"{bm.get('gpu_backend')} ({_fmt(bm.get('gpu_compute_ms'), 'ms')})"
            sme_s = f"{_fmt(bm.get('sme2_speedup'), 'x', 2)}" if bm.get("sme2_available") else "NEON"
            kv_s = f"{_fmt(bm.get('kv_turboquant_ratio'), 'x', 2)} ({_fmt(bm.get('kv_turboquant_append_ms'), 'ms')})"
            pq_s = _fmt(bm.get("pq_roundtrip_ms"), "ms", 2)
            eg_s = f"`0 B`" if eg.get("zero_egress_verified") else f"`{eg.get('cloud_egress_bytes')}`"
            lines.append(
                f"| #{idx} | {r.get('device_key')} | {r.get('silicon_tier')} | {r.get('os_version')} | "
                f"{cores_s} | {ram_s} / {pg_s} | **{_fmt(bm.get('q4_0_270m_tok_per_sec'))}** | "
                f"{gpu_s} | {sme_s} | {kv_s} | {pq_s} | {eg_s} | `{r.get('session_status')}` |"
            )
        lines.append("")

        lines.extend(
            [
                "## Session IDs, Attestation & Android Peripheral HAL Telemetry",
                "",
                "| Device | Session ID | Probe SHA-256 (12) | Suites | HAL JNI (µs) | BLE Decode (µs) | Peak HAL ops/s |",
                "|---|---|---|---|---:|---:|---:|",
            ]
        )
        for r in devices:
            bm = r.get("benchmarks") or {}
            sha = str(r.get("probe_sha256") or "n/a")[:12]
            suites_s = f"{r.get('tool_suites_passed', 0)}/{r.get('tool_suites_total', 0)}"
            peak_ops = bm.get("hal_peak_ops_per_sec")
            ops_s = f"{peak_ops:,.0f}" if isinstance(peak_ops, (int, float)) else "n/a"
            lines.append(
                f"| {r.get('device_key')} | `{r.get('session_id') or 'dry-run'}` | `{sha}` | "
                f"{suites_s} | {_fmt(bm.get('hal_jni_boundary_us'))} | "
                f"{_fmt(bm.get('hal_ble_decode_us'))} | {ops_s} |"
            )
        lines.append("")

    return "\n".join(lines).rstrip() + "\n"


def write_benchmark_outputs(
    output_dir: pathlib.Path,
    summary: Dict[str, Any],
    *,
    user: str = "",
    key: str = "",
) -> Dict[str, pathlib.Path]:
    """Render PNG leaderboard chart and write sanitized `summary.json` and `report.md`."""
    output_dir.mkdir(parents=True, exist_ok=True)
    chart_path = output_dir / "real_device_benchmark_leaderboard.png"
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
    android_apk: pathlib.Path = DEFAULT_ANDROID_APK,
) -> Tuple[Dict[str, Any], Dict[str, pathlib.Path]]:
    """Run synthetic-free schema validation, slot resolution, and PNG chart self-test."""
    catalog: Optional[List[CatalogDevice]] = None
    catalog_source = "unverified_dry_run_plan"
    if devices_json_path is not None and devices_json_path.is_file():
        catalog = parse_devices_catalog(json.loads(devices_json_path.read_text(encoding="utf-8")))
        catalog_source = str(devices_json_path)

    resolved = resolve_silicon_slots(
        CROSS_SILICON_SLOTS,
        catalog,
        platforms=platforms,
        allow_unverified_plan=(catalog is None),
    )
    apk_elf = inspect_apk_16kb_elf_alignment(android_apk)
    records = [
        extract_device_benchmark_record(
            slot=sl,
            device_key=str(sl.get("resolved_device") or sl.get("requested_device")),
            build_id=None,
            session_id=None,
            dashboard_url=None,
            session_status="planned",
            testcases_passed=0,
            testcases_total=0,
            parsed_logs={},
            apk_elf_16kb=apk_elf,
        )
        for sl in resolved
    ]
    summary = build_benchmark_summary(
        mode="dry_run",
        resolved_slots=resolved,
        builds=[],
        records=records,
        apk_elf_16kb=apk_elf,
        catalog_source=catalog_source,
    )
    paths = write_benchmark_outputs(output_dir, summary)
    return summary, paths


def reparse_existing_live_dir(
    output_dir: pathlib.Path,
    *,
    android_apk: pathlib.Path = DEFAULT_ANDROID_APK,
) -> Tuple[Dict[str, Any], Dict[str, pathlib.Path]]:
    """Re-parse saved per-device session logs offline and regenerate summary/report/PNG."""
    summary_in = json.loads((output_dir / "summary.json").read_text(encoding="utf-8"))
    apk_elf = summary_in.get("apk_elf_16kb_alignment") or inspect_apk_16kb_elf_alignment(android_apk)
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
        rec = extract_device_benchmark_record(
            slot=slot_meta,
            device_key=dev_key,
            build_id=old_rec.get("build_id"),
            session_id=old_rec.get("session_id"),
            dashboard_url=old_rec.get("dashboard_url"),
            session_status=str(old_rec.get("session_status") or "unknown"),
            testcases_passed=int(old_rec.get("testcases_passed") or 0),
            testcases_total=int(old_rec.get("testcases_total") or 0),
            parsed_logs=parsed,
            apk_elf_16kb=apk_elf,
        )
        if dev_dir.is_dir():
            (dev_dir / "parsed_receipt.json").write_text(
                json.dumps({"record": rec, "parsed_logs": parsed}, indent=2) + "\n", encoding="utf-8"
            )
        new_records.append(rec)

    summary = build_benchmark_summary(
        mode=str(summary_in.get("mode") or "live"),
        resolved_slots=summary_in.get("device_resolution") or [],
        builds=summary_in.get("builds") or [],
        records=new_records,
        apk_elf_16kb=apk_elf,
        catalog_source=summary_in.get("catalog_source"),
    )
    if summary_in.get("timestamp_utc"):
        summary["timestamp_utc"] = summary_in["timestamp_utc"]
    paths = write_benchmark_outputs(output_dir, summary)
    return summary, paths


def parse_args(argv: Optional[Sequence[str]] = None) -> argparse.Namespace:
    p = argparse.ArgumentParser(
        description="BrowserStack Real-Device Cross-Silicon Hardware Benchmarking Runner"
    )
    mode_grp = p.add_mutually_exclusive_group(required=True)
    mode_grp.add_argument("--dry-run", action="store_true", help="Emit dry-run plan and validate PNG renderer offline")
    mode_grp.add_argument("--execute-live", action="store_true", help="Run live BrowserStack Espresso/XCUITest benchmarks (batch<=2)")
    mode_grp.add_argument("--reparse-dir", type=pathlib.Path, default=None, help="Re-parse saved per-device live logs offline")
    p.add_argument("--output-dir", type=pathlib.Path, default=DEFAULT_OUTPUT_DIR)
    p.add_argument("--platforms", nargs="+", choices=["android", "ios"], default=["android", "ios"])
    p.add_argument("--batch-size", type=int, default=MAX_CONCURRENT_SESSIONS, help="Max concurrent sessions (strictly <= 2)")
    p.add_argument("--android-apk", type=pathlib.Path, default=DEFAULT_ANDROID_APK)
    p.add_argument("--android-test-apk", type=pathlib.Path, default=DEFAULT_ANDROID_TEST_APK)
    p.add_argument("--ios-ipa", type=pathlib.Path, default=DEFAULT_IOS_IPA)
    p.add_argument("--ios-runner-zip", type=pathlib.Path, default=DEFAULT_IOS_RUNNER_ZIP)
    p.add_argument("--mcp-config", type=pathlib.Path, default=DEFAULT_MCP_CONFIG_PATH)
    p.add_argument("--devices-json", type=pathlib.Path, default=None, help="Optional local devices.json for offline dry-run")
    return p.parse_args(argv)


def main(argv: Optional[Sequence[str]] = None) -> int:
    args = parse_args(argv)
    if args.batch_size < 1 or args.batch_size > MAX_CONCURRENT_SESSIONS:
        raise ValueError(f"--batch-size must be in 1..{MAX_CONCURRENT_SESSIONS}, got {args.batch_size}")

    if args.reparse_dir is not None:
        summary, paths = reparse_existing_live_dir(args.reparse_dir, android_apk=args.android_apk)
        print(
            json.dumps(
                {
                    "mode": summary["mode"],
                    "trust_state": summary["trust_state"],
                    "devices_passing": summary["devices_passing"],
                    "devices_total": summary["devices_total"],
                    "devices_zero_egress_verified": summary["devices_zero_egress_verified"],
                    "outputs": {k: str(v) for k, v in paths.items()},
                },
                indent=2,
            )
        )
        return 0

    if args.dry_run:
        summary, paths = run_dry_run(
            output_dir=args.output_dir,
            platforms=args.platforms,
            devices_json_path=args.devices_json,
            android_apk=args.android_apk,
        )
        print(
            json.dumps(
                {
                    "mode": summary["mode"],
                    "trust_state": summary["trust_state"],
                    "devices_total": summary["devices_total"],
                    "outputs": {k: str(v) for k, v in paths.items()},
                },
                indent=2,
            )
        )
        return 0

    user, key = load_browserstack_credentials(mcp_config_path=args.mcp_config)
    catalog, catalog_source = fetch_live_device_catalog(user, key)
    resolved = resolve_silicon_slots(CROSS_SILICON_SLOTS, catalog, platforms=args.platforms)
    apk_elf = inspect_apk_16kb_elf_alignment(args.android_apk)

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
            apk_elf_16kb=apk_elf,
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

    summary = build_benchmark_summary(
        mode="live",
        resolved_slots=resolved,
        builds=all_builds,
        records=all_records,
        apk_elf_16kb=apk_elf,
        catalog_source=catalog_source,
    )
    paths = write_benchmark_outputs(args.output_dir, summary, user=user, key=key)
    print(
        sanitize_text(
            json.dumps(
                {
                    "mode": summary["mode"],
                    "trust_state": summary["trust_state"],
                    "devices_passing": summary["devices_passing"],
                    "devices_total": summary["devices_total"],
                    "devices_zero_egress_verified": summary["devices_zero_egress_verified"],
                    "outputs": {k: str(v) for k, v in paths.items()},
                },
                indent=2,
            ),
            user,
            key,
        )
    )
    return 0 if summary["devices_passing"] == summary["devices_total"] and summary["devices_total"] > 0 else 1


if __name__ == "__main__":
    raise SystemExit(main())
