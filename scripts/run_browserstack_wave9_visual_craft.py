#!/usr/bin/env python3
"""BrowserStack Wave 9 Live Real-Device Visual Craft Verification Harness.

Verifies the 4 Wave 9 mobile visual & craft upgrades across 6 real physical devices
(3 Apple + 3 Android) on BrowserStack App Automate XCUITest v2 and Espresso v2:
  1. iPhone 16e (iOS 18.3) modal-sheet scroll fix (`Wave7AppsAndStylesRealDeviceUITests` -> 3/3 PASS).
  2. Animated Selfware Fox in Wax Stamp & Per-Device Silicon Motion Badges (`FoxWaxSealAndDeviceMotionKit`).
  3. 6 Artistic Flowy Loading/Waiting Canvases wired into live navigation (`loading_gallery`).
  4. Live UI Sculptor expanded to 16 Fresh Styles + 6 Surface Materials.

100% Python 3.9+ standard-library only (bare `--without-pip` venv compatible).
Strict credential hygiene: reads credentials purely in-memory and redacts all artifacts.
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
import tempfile
import time
import urllib.error
import urllib.parse
import urllib.request
import zlib
from typing import Any, Callable, Dict, Iterable, List, Mapping, Optional, Sequence, Set, Tuple

SCHEMA_VERSION = "selfware-bs-wave9-visual-craft/1.0"
WAVE_NAME = "wave9_visual_craft"
WAVE9_RECEIPT_MARKER = "SELFWARE_WAVE9_RECEIPT:"
WAVE7_RECEIPT_MARKER = "SELFWARE_IOS_VISUAL_E2E_RECEIPT:"
TRAFFICSTATS_RE = re.compile(r"TrafficStats\s+UID\s+TX\s+delta=(\d+)\s*B")
OS_VERSION_RE = re.compile(r"^\s*(\d+)(?:\.(\d+))?(?:\.(\d+))?(.*)$")
DEVICE_OS_SUFFIX_RE = re.compile(r"^(.*)-(\d+(?:\.\d+)*(?:\s+[A-Za-z0-9._-]+)?)\s*$")

ESPRESSO_API = "https://api-cloud.browserstack.com/app-automate/espresso/v2"
XCUITEST_API = "https://api-cloud.browserstack.com/app-automate/xcuitest/v2"
ESPRESSO_DEVICES_URL = f"{ESPRESSO_API}/devices"
XCUITEST_DEVICES_URL = f"{XCUITEST_API}/devices"
DEVICES_FALLBACK_URL = "https://api-cloud.browserstack.com/app-automate/devices.json"

MAX_CONCURRENT_SESSIONS = 2
MIN_ANDROID_OS_MAJOR = 12
MIN_IOS_OS_MAJOR = 17

DEFAULT_MCP_CONFIG_PATHS: Tuple[pathlib.Path, ...] = (
    pathlib.Path.home() / ".gemini" / "antigravity-cli" / "mcp_config.json",
    pathlib.Path.home() / ".gemini" / "config" / "mcp_config.json",
)
DEFAULT_ANDROID_APK = pathlib.Path(
    "/Users/ivo/.cache/selfware-work/release-v0915-mobile/mobile/android/"
    "SelfwareSubstrate/app/build/outputs/apk/debug/app-debug.apk"
)
DEFAULT_ANDROID_TEST_APK = pathlib.Path(
    "/Users/ivo/.cache/selfware-work/release-v0915-mobile/mobile/android/"
    "SelfwareSubstrate/app/build/outputs/apk/androidTest/debug/app-debug-androidTest.apk"
)
DEFAULT_IOS_IPA = pathlib.Path("/tmp/sw-wave9-ios-dd/pkg/SelfwareSubstrate-ios-arm64.ipa")
DEFAULT_IOS_RUNNER_ZIP = pathlib.Path(
    "/tmp/sw-wave9-ios-dd/pkg/SelfwareSubstrateRealDeviceUITests-Runner.zip"
)
DEFAULT_OUTPUT_DIR = pathlib.Path(
    "/Users/ivo/.gemini/antigravity-cli/brain/90e50ec0-cd2a-463e-95e5-3560cbc1c639/"
    "browserstack_wave9_visual_craft"
)

ANDROID_WAVE9_CLASSES: Tuple[str, ...] = (
    "design.selfware.substrate.Wave9VisualCraftInstrumentedTest",
)
IOS_WAVE9_ONLY_TESTING: Tuple[str, ...] = (
    "SelfwareSubstrateRealDeviceUITests/Wave9VisualCraftRealDeviceUITests",
)
IOS_WAVE7_AND_WAVE9_ONLY_TESTING: Tuple[str, ...] = (
    "SelfwareSubstrateRealDeviceUITests/Wave7AppsAndStylesRealDeviceUITests",
    "SelfwareSubstrateRealDeviceUITests/Wave9VisualCraftRealDeviceUITests",
)


@dataclass(frozen=True)
class Wave9DeviceSlot:
    slot_id: str
    platform: str
    role: str
    form_factor: str
    preferred: str
    fallbacks: Tuple[str, ...] = ()
    min_os_major: int = 12
    include_wave7_regression: bool = False


TARGET_DEVICE_SLOTS: Tuple[Wave9DeviceSlot, ...] = (
    Wave9DeviceSlot(
        slot_id="ios_iphone_16e",
        platform="ios",
        role="Compact iPhone 16e (iOS 18.3) Wave 7 TC #1 modal-sheet fix + Wave 9 visual craft",
        form_factor="phone",
        preferred="iPhone 16e-18",
        fallbacks=("iPhone 16e-18.3", "iPhone 16e-18.0", "iPhone 16-18"),
        min_os_major=18,
        include_wave7_regression=True,
    ),
    Wave9DeviceSlot(
        slot_id="ios_iphone_16_pro_max",
        platform="ios",
        role="Flagship Apple A18 Pro Dynamic Island + 120 Hz Fox Seal & 16x6 Sculptor",
        form_factor="phone",
        preferred="iPhone 16 Pro Max-18",
        fallbacks=("iPhone 16 Pro-18", "iPhone 17 Pro Max-26"),
        min_os_major=17,
    ),
    Wave9DeviceSlot(
        slot_id="ios_ipad_air_13_2025",
        platform="ios",
        role="13-inch M3 iPad Air Bento split-canvas, Flowy Gallery & Fox Seal",
        form_factor="tablet",
        preferred="iPad Air 13 2025-18",
        fallbacks=("iPad Pro 13 2024-18", "iPad Pro 13 2024-17"),
        min_os_major=17,
    ),
    Wave9DeviceSlot(
        slot_id="android_pixel_10_pro",
        platform="android",
        role="Google Pixel 10 Pro (Android 16) Flowy Gallery, Fox Seal & 16x6 Fresh Styles",
        form_factor="phone",
        preferred="Google Pixel 10 Pro-16.0",
        fallbacks=("Google Pixel 9 Pro-15.0", "Google Pixel 10-16.0"),
        min_os_major=14,
    ),
    Wave9DeviceSlot(
        slot_id="android_s25_ultra",
        platform="android",
        role="Samsung Galaxy S25 Ultra (Android 15) Flowy Gallery, Fox Seal & 16x6 Fresh Styles",
        form_factor="phone",
        preferred="Samsung Galaxy S25 Ultra-15.0",
        fallbacks=("Samsung Galaxy S26 Ultra-16.0", "Samsung Galaxy S24 Ultra-14.0"),
        min_os_major=14,
    ),
    Wave9DeviceSlot(
        slot_id="android_tab_s10_plus",
        platform="android",
        role="Samsung Galaxy Tab S10 Plus (Android 15) Large-screen Flowy Gallery & Sculptor",
        form_factor="tablet",
        preferred="Samsung Galaxy Tab S10 Plus-15.0",
        fallbacks=("Samsung Galaxy Tab S11-16.0", "Samsung Galaxy Tab S9-13.0"),
        min_os_major=13,
    ),
)


# ---------------------------------------------------------------------------
# Credential Loading & Sanitization (Zero Secret Leaks)
# ---------------------------------------------------------------------------


def load_browserstack_credentials(
    mcp_config_paths: Sequence[pathlib.Path] = DEFAULT_MCP_CONFIG_PATHS,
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

    if allow_mcp_fallback:
        for cfg_path in mcp_config_paths:
            if cfg_path is not None and cfg_path.is_file():
                cfg = json.loads(cfg_path.read_text(encoding="utf-8"))
                bs_env = ((cfg.get("mcpServers") or {}).get("browserstack") or {}).get("env") or {}
                user = str(bs_env.get("BROWSERSTACK_USERNAME") or "").strip()
                key = str(bs_env.get("BROWSERSTACK_ACCESS_KEY") or "").strip()
                if user and key:
                    return user, key

    raise RuntimeError(
        "BrowserStack credentials unavailable. Export BROWSERSTACK_USERNAME and "
        "BROWSERSTACK_ACCESS_KEY or configure mcp_config.json."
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


def parse_devices_catalog(payload: Any, platform_filter: Optional[str] = None) -> List[CatalogDevice]:
    """Parse BrowserStack device catalog payloads into deduplicated real devices."""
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
        if platform_filter and plat != platform_filter:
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


def resolve_device_slots(
    slots: Sequence[Wave9DeviceSlot],
    catalog: Optional[Sequence[CatalogDevice]],
    *,
    allow_unverified: bool = False,
) -> List[Dict[str, Any]]:
    """Resolve Wave 9 device slots dynamically against BrowserStack live catalog."""
    if catalog is None:
        if not allow_unverified:
            raise RuntimeError("Cannot resolve devices for live run without BrowserStack catalog.")
        return [
            {
                "slot_id": s.slot_id,
                "platform": s.platform,
                "role": s.role,
                "form_factor": s.form_factor,
                "include_wave7_regression": s.include_wave7_regression,
                "requested_device": s.preferred,
                "resolved_device": s.preferred,
                "resolved_os_version": split_device_string(s.preferred)[1],
                "resolution_status": "planned_unverified",
            }
            for s in slots
        ]

    by_norm: Dict[str, CatalogDevice] = {
        f"{d.platform}:{normalize_device_key(d.device_key)}": d for d in catalog
    }
    claimed: Set[str] = set()
    rows: List[Dict[str, Any]] = []

    def _ok(d: CatalogDevice, s: Wave9DeviceSlot) -> bool:
        floor = max(MIN_IOS_OS_MAJOR if s.platform == "ios" else MIN_ANDROID_OS_MAJOR, s.min_os_major)
        return (
            d.platform == s.platform
            and d.os_major >= floor
            and not d.is_beta
            and f"{d.platform}:{normalize_device_key(d.device_key)}" not in claimed
        )

    for slot in slots:
        chosen: Optional[CatalogDevice] = None
        status = "unresolved"
        pref = by_norm.get(f"{slot.platform}:{normalize_device_key(slot.preferred)}")
        if pref and _ok(pref, slot):
            chosen, status = pref, "exact_match"
        if chosen is None:
            for fb in slot.fallbacks:
                cand = by_norm.get(f"{slot.platform}:{normalize_device_key(fb)}")
                if cand and _ok(cand, slot):
                    chosen, status = cand, "fallback_match"
                    break
        if chosen is None:
            # Prefix match on preferred device name (e.g., iPhone 16e-18 vs iPhone 16e-18.3)
            pref_name = split_device_string(slot.preferred)[0].lower()
            cands = [d for d in catalog if _ok(d, slot) and d.device.lower() == pref_name]
            if cands:
                chosen, status = cands[0], "os_minor_match"
        if chosen is None:
            cands = [d for d in catalog if _ok(d, slot) and d.form_factor == slot.form_factor]
            if cands:
                chosen, status = cands[0], "dynamic_form_factor_match"
        if chosen is not None:
            claimed.add(f"{chosen.platform}:{normalize_device_key(chosen.device_key)}")
        rows.append(
            {
                "slot_id": slot.slot_id,
                "platform": slot.platform,
                "role": slot.role,
                "form_factor": slot.form_factor,
                "include_wave7_regression": slot.include_wave7_regression,
                "requested_device": slot.preferred,
                "resolved_device": chosen.device_key if chosen else None,
                "resolved_os_version": chosen.os_version if chosen else None,
                "resolution_status": status,
            }
        )
    return rows


# ---------------------------------------------------------------------------
# Pure-Python Stdlib PNG Decoder & Contact-Sheet Composer (Zero Pillow/PIL)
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
    "=": ("00000", "00000", "11111", "00000", "11111", "00000", "00000"),
    " ": ("00000", "00000", "00000", "00000", "00000", "00000", "00000"),
}


@dataclass(frozen=True)
class DecodedImage:
    width: int
    height: int
    rgb: bytes  # tightly packed width * height * 3 bytes


def _paeth(a: int, b: int, c: int) -> int:
    p = a + b - c
    pa = abs(p - a)
    pb = abs(p - b)
    pc = abs(p - c)
    if pa <= pb and pa <= pc:
        return a
    if pb <= pc:
        return b
    return c


def decode_png_bytes(data: bytes) -> DecodedImage:
    """Decode PNG bytes (color types 0/2/3/4/6, bit depth 8/16, non-interlaced) to RGB."""
    if len(data) < 33 or data[:8] != _PNG_SIG:
        raise ValueError("Not a valid PNG byte stream")
    pos = 8
    width = height = bit_depth = color_type = interlace = 0
    palette: List[Tuple[int, int, int]] = []
    idat_parts: List[bytes] = []
    while pos + 12 <= len(data):
        length = struct.unpack(">I", data[pos : pos + 4])[0]
        ctype = data[pos + 4 : pos + 8]
        chunk = data[pos + 8 : pos + 8 + length]
        pos += 12 + length
        if ctype == b"IHDR":
            width, height, bit_depth, color_type, _, _, interlace = struct.unpack(">IIBBBBB", chunk)
        elif ctype == b"PLTE":
            palette = [(chunk[i], chunk[i + 1], chunk[i + 2]) for i in range(0, len(chunk) - 2, 3)]
        elif ctype == b"IDAT":
            idat_parts.append(chunk)
        elif ctype == b"IEND":
            break
    if width <= 0 or height <= 0 or interlace != 0:
        raise ValueError(f"Unsupported PNG geometry/interlace: {width}x{height} interlace={interlace}")
    if bit_depth not in (8, 16):
        raise ValueError(f"Unsupported PNG bit depth: {bit_depth}")
    channels = {0: 1, 2: 3, 3: 1, 4: 2, 6: 4}.get(color_type)
    if channels is None:
        raise ValueError(f"Unsupported PNG color type: {color_type}")
    raw = zlib.decompress(b"".join(idat_parts))
    bpp = channels * (bit_depth // 8)
    stride = width * bpp
    rgb = bytearray(width * height * 3)
    prev = bytearray(stride)
    idx = 0
    for y in range(height):
        flt = raw[idx]
        idx += 1
        row = bytearray(raw[idx : idx + stride])
        idx += stride
        if flt == 1:
            for i in range(bpp, stride):
                row[i] = (row[i] + row[i - bpp]) & 0xFF
        elif flt == 2:
            for i in range(stride):
                row[i] = (row[i] + prev[i]) & 0xFF
        elif flt == 3:
            for i in range(stride):
                left = row[i - bpp] if i >= bpp else 0
                row[i] = (row[i] + ((left + prev[i]) >> 1)) & 0xFF
        elif flt == 4:
            for i in range(stride):
                left = row[i - bpp] if i >= bpp else 0
                up = prev[i]
                ul = prev[i - bpp] if i >= bpp else 0
                row[i] = (row[i] + _paeth(left, up, ul)) & 0xFF
        elif flt != 0:
            raise ValueError(f"Unknown PNG filter {flt}")
        prev = row
        out_off = y * width * 3
        step_b = bit_depth // 8
        if color_type == 2 and step_b == 1:
            rgb[out_off : out_off + width * 3] = row
        elif color_type == 6 and step_b == 1:
            for x in range(width):
                s = x * 4
                d = out_off + x * 3
                rgb[d] = row[s]
                rgb[d + 1] = row[s + 1]
                rgb[d + 2] = row[s + 2]
        elif color_type == 3:
            for x in range(width):
                r_c, g_c, b_c = palette[row[x]] if row[x] < len(palette) else (0, 0, 0)
                d = out_off + x * 3
                rgb[d], rgb[d + 1], rgb[d + 2] = r_c, g_c, b_c
        else:
            for x in range(width):
                s = x * bpp
                d = out_off + x * 3
                if color_type in (0, 4):
                    v = row[s]
                    rgb[d] = rgb[d + 1] = rgb[d + 2] = v
                else:
                    rgb[d] = row[s]
                    rgb[d + 1] = row[s + step_b]
                    rgb[d + 2] = row[s + 2 * step_b]
    return DecodedImage(width=width, height=height, rgb=bytes(rgb))


def measure_image_luma(img: DecodedImage) -> Tuple[float, float]:
    """Compute sampled mean and std luminance (Rec.709) on a decoded RGB image."""
    sx = max(1, img.width // 64)
    sy = max(1, img.height // 96)
    sum_y = 0.0
    sum_y2 = 0.0
    n = 0
    buf = img.rgb
    w = img.width
    for y in range(0, img.height, sy):
        row_off = y * w * 3
        for x in range(0, w, sx):
            o = row_off + x * 3
            luma = (0.2126 * buf[o] + 0.7152 * buf[o + 1] + 0.0722 * buf[o + 2]) / 255.0
            sum_y += luma
            sum_y2 += luma * luma
            n += 1
    if n == 0:
        return 0.5, 0.0
    mean = sum_y / n
    var = max(0.0, (sum_y2 / n) - mean * mean)
    return round(mean, 4), round(math.sqrt(var), 4)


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


def crop_black_pillarbox(img: DecodedImage) -> DecodedImage:
    """Trim solid black side pillarboxes (e.g. BrowserStack 1:1 Android MP4 padding)."""
    buf = img.rgb
    w, h = img.width, img.height
    x0, x1 = 0, w - 1
    probe_ys = [h // 6, h // 3, h // 2, (2 * h) // 3, (5 * h) // 6]
    while x0 < w // 3:
        if any(max(buf[(y * w + x0) * 3], buf[(y * w + x0) * 3 + 1], buf[(y * w + x0) * 3 + 2]) > 12 for y in probe_ys):
            break
        x0 += 1
    while x1 > (2 * w) // 3:
        if any(max(buf[(y * w + x1) * 3], buf[(y * w + x1) * 3 + 1], buf[(y * w + x1) * 3 + 2]) > 12 for y in probe_ys):
            break
        x1 -= 1
    nw = x1 - x0 + 1
    if x0 == 0 and x1 == w - 1:
        return img
    if nw < w // 5:
        return img
    out = bytearray(nw * h * 3)
    for y in range(h):
        src_off = (y * w + x0) * 3
        dst_off = y * nw * 3
        out[dst_off : dst_off + nw * 3] = buf[src_off : src_off + nw * 3]
    return DecodedImage(width=nw, height=h, rgb=bytes(out))


def resize_rgb_image(img: DecodedImage, target_w: int, target_h: int) -> DecodedImage:
    """Fast area-averaged pure-Python downscaler producing sharp thumbnails."""
    tw = max(1, target_w)
    th = max(1, target_h)
    src = img.rgb
    sw, sh = img.width, img.height
    out = bytearray(tw * th * 3)
    for dy in range(th):
        sy0 = (dy * sh) // th
        sy1 = max(sy0 + 1, ((dy + 1) * sh) // th)
        sy_mid = min(sh - 1, (sy0 + sy1) // 2)
        ys = (sy0, sy_mid) if sy1 - sy0 > 1 else (sy0,)
        for dx in range(tw):
            sx0 = (dx * sw) // tw
            sx1 = max(sx0 + 1, ((dx + 1) * sw) // tw)
            sx_mid = min(sw - 1, (sx0 + sx1) // 2)
            xs = (sx0, sx_mid) if sx1 - sx0 > 1 else (sx0,)
            r_sum = g_sum = b_sum = 0
            cnt = 0
            for sy in ys:
                row_off = sy * sw * 3
                for sx in xs:
                    o = row_off + sx * 3
                    r_sum += src[o]
                    g_sum += src[o + 1]
                    b_sum += src[o + 2]
                    cnt += 1
            do = (dy * tw + dx) * 3
            out[do] = r_sum // cnt
            out[do + 1] = g_sum // cnt
            out[do + 2] = b_sum // cnt
    return DecodedImage(width=tw, height=th, rgb=bytes(out))


class _Canvas:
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

    def stroke_rect(self, x0: int, y0: int, x1: int, y1: int, rgb: Tuple[int, int, int], t: int = 1) -> None:
        self.fill_rect(x0, y0, x1, y0 + t, rgb)
        self.fill_rect(x0, y1 - t, x1, y1, rgb)
        self.fill_rect(x0, y0, x0 + t, y1, rgb)
        self.fill_rect(x1 - t, y0, x1, y1, rgb)

    def blit(self, x0: int, y0: int, img: DecodedImage) -> None:
        w = self.width
        src = img.rgb
        sw = img.width
        for y in range(img.height):
            ty = y0 + y
            if ty < 0 or ty >= self.height:
                continue
            sx0 = max(0, -x0)
            sx1 = min(sw, self.width - x0)
            if sx0 >= sx1:
                continue
            dst_off = (ty * w + (x0 + sx0)) * 3
            src_off = (y * sw + sx0) * 3
            nbytes = (sx1 - sx0) * 3
            self.buf[dst_off : dst_off + nbytes] = src[src_off : src_off + nbytes]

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

    def to_png_bytes(self) -> bytes:
        return encode_png_rgb(self.width, self.height, bytes(self.buf))


def render_visual_contact_sheet(
    device_records: Sequence[Mapping[str, Any]],
    output_path: pathlib.Path,
    *,
    mode: str = "live",
    timestamp_utc: Optional[str] = None,
) -> Dict[str, Any]:
    """Compose a crisp pure-Python stdlib PNG contact sheet from pulled physical device screenshots."""
    ts = timestamp_utc or dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%d %H:%M UTC")
    cols_per_device = 4
    tile_w, tile_h = 260, 420
    pad_x, pad_y = 18, 16
    row_header_h = 46
    row_h = row_header_h + tile_h + 44
    margin_x = 28
    header_h = 112
    width = margin_x * 2 + cols_per_device * tile_w + (cols_per_device - 1) * pad_x
    rows = max(1, len(device_records))
    height = header_h + rows * (row_h + pad_y) + 46

    bg = (11, 17, 32)
    panel = (17, 24, 39)
    tile_bg = (22, 32, 52)
    border = (45, 62, 92)
    fg = (241, 245, 249)
    muted = (148, 163, 184)
    green = (16, 185, 129)
    amber = (245, 158, 11)
    rose = (244, 63, 94)

    c = _Canvas(width, height, bg)
    c.fill_rect(margin_x, 18, width - margin_x, 96, panel)
    c.stroke_rect(margin_x, 18, width - margin_x, 96, border, t=1)
    c.draw_text(margin_x + 18, 30, "SELFWARE WAVE 9 REAL-DEVICE VISUAL CRAFT CONTACT SHEET", fg, scale=2, max_px=width - 100)
    pass_cnt = sum(1 for r in device_records if str(r.get("session_status", "")).lower() == "passed")
    zero_cnt = sum(1 for r in device_records if r.get("zero_egress_verified"))
    sub = f"MODE: {mode.upper()} | {pass_cnt}/{len(device_records)} PASS | 0 B EGRESS {zero_cnt}/{len(device_records)} | {ts}"
    c.draw_text(margin_x + 18, 62, sub, green if (device_records and pass_cnt == len(device_records)) else amber, scale=2, max_px=width - 100)

    preferred_order = (
        "01_wave9_loading_gallery",
        "03_wave9_loading_molten_wax",
        "06_wave9_sculptor_fox_seal",
        "07_wave9_sculptor_16_styles",
        "08_wave9_sculptor_light",
        "04_wave9_loading_celestial",
        "02_studio_automation",
    )

    for r_idx, rec in enumerate(device_records):
        ry = header_h + r_idx * (row_h + pad_y)
        c.fill_rect(margin_x, ry, width - margin_x, ry + row_h, panel)
        c.stroke_rect(margin_x, ry, width - margin_x, ry + row_h, border, t=1)

        dev_label = str(rec.get("device_key") or "UNKNOWN")
        plat = str(rec.get("platform") or "").upper()
        st = str(rec.get("session_status") or "planned").upper()
        tc_p = int(rec.get("testcases_passed") or 0)
        tc_t = int(rec.get("testcases_total") or 0)
        st_col = green if st == "PASSED" else (rose if st == "FAILED" else amber)
        c.draw_text(margin_x + 16, ry + 14, f"{plat} | {dev_label}", fg, scale=2, max_px=640)
        eg_txt = "0 B TX" if rec.get("zero_egress_verified") else "EGRESS CHK"
        c.draw_text(width - margin_x - 360, ry + 14, f"{st} {tc_p}/{tc_t} | {eg_txt}", st_col, scale=2, max_px=344)

        shots = [pathlib.Path(p) for p in (rec.get("screenshot_paths") or []) if pathlib.Path(p).is_file()]
        chosen_shots: List[pathlib.Path] = []
        used: Set[pathlib.Path] = set()
        for pref in preferred_order:
            for sp in shots:
                if sp not in used and pref in sp.stem.lower():
                    chosen_shots.append(sp)
                    used.add(sp)
                    break
            if len(chosen_shots) >= cols_per_device:
                break
        for sp in shots:
            if len(chosen_shots) >= cols_per_device:
                break
            if sp not in used:
                chosen_shots.append(sp)
                used.add(sp)

        for col_idx in range(cols_per_device):
            tx = margin_x + col_idx * (tile_w + pad_x)
            ty = ry + row_header_h
            c.fill_rect(tx, ty, tx + tile_w, ty + tile_h, tile_bg)
            c.stroke_rect(tx, ty, tx + tile_w, ty + tile_h, border, t=1)
            if col_idx < len(chosen_shots):
                sp = chosen_shots[col_idx]
                try:
                    decoded = crop_black_pillarbox(decode_png_bytes(sp.read_bytes()))
                    scale_fit = min((tile_w - 8) / decoded.width, (tile_h - 8) / decoded.height)
                    nw = max(1, int(round(decoded.width * scale_fit)))
                    nh = max(1, int(round(decoded.height * scale_fit)))
                    thumb = resize_rgb_image(decoded, nw, nh)
                    ox = tx + (tile_w - nw) // 2
                    oy = ty + (tile_h - nh) // 2
                    c.blit(ox, oy, thumb)
                except Exception:
                    c.draw_text(tx + 12, ty + tile_h // 2, "DECODE ERR", rose, scale=2, max_px=tile_w - 24)
                c.draw_text(tx + 6, ty + tile_h + 10, sp.stem, muted, scale=1, max_px=tile_w - 12)
            else:
                c.draw_text(tx + 18, ty + tile_h // 2, "PENDING" if mode != "live" else "NO FRAME", muted, scale=2, max_px=tile_w - 36)

    c.draw_text(
        margin_x,
        height - 28,
        f"SCHEMA {SCHEMA_VERSION} | BATCH_SIZE <= {MAX_CONCURRENT_SESSIONS} | PURE PYTHON STDLIB PNG",
        muted,
        scale=2,
        max_px=width - 2 * margin_x,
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
# Receipt Parsing & Video Milestone Alignment
# ---------------------------------------------------------------------------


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


def parse_wave9_logs(log_texts: Sequence[str]) -> Dict[str, Any]:
    """Parse SELFWARE_WAVE9_RECEIPT, Wave 7 iOS receipts, and TrafficStats lines."""
    combined = "\n".join(t for t in log_texts if t)
    wave9_receipts = extract_balanced_json_after(combined, WAVE9_RECEIPT_MARKER)
    wave7_receipts = extract_balanced_json_after(combined, WAVE7_RECEIPT_MARKER)
    traffic_deltas = [int(m.group(1)) for m in TRAFFICSTATS_RE.finditer(combined)]

    dedup_w9: List[Dict[str, Any]] = []
    seen_w9: Set[str] = set()
    for r in wave9_receipts:
        sig = f"{r.get('suite')}:{len(r.get('milestones') or [])}"
        if sig not in seen_w9:
            seen_w9.add(sig)
            dedup_w9.append(r)

    dedup_w7: List[Dict[str, Any]] = []
    seen_w7: Set[str] = set()
    for r in wave7_receipts:
        sig = f"{r.get('suite')}:{len(r.get('milestones') or [])}"
        if sig not in seen_w7:
            seen_w7.add(sig)
            dedup_w7.append(r)

    egress_values: List[int] = []
    for r in dedup_w9 + dedup_w7:
        for k in ("ambient_egress_bytes", "cloud_egress_bytes"):
            val = r.get(k)
            if isinstance(val, int) and not isinstance(val, bool):
                egress_values.append(val)
    egress_values.extend(traffic_deltas)

    max_egress = max(egress_values) if egress_values else None
    zero_egress = bool(egress_values) and max_egress == 0
    return {
        "wave9_receipts": dedup_w9,
        "wave7_receipts": dedup_w7,
        "traffic_stats_deltas": traffic_deltas,
        "ambient_egress_bytes": max_egress,
        "zero_egress_verified": zero_egress,
    }


def _curl_call(
    method: str,
    url: str,
    user: str,
    key: str,
    *,
    json_body: Optional[Dict[str, Any]] = None,
    form_file: Optional[pathlib.Path] = None,
    out_file: Optional[pathlib.Path] = None,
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
    if out_file is not None:
        out_file.parent.mkdir(parents=True, exist_ok=True)
        cmd.extend(["-o", str(out_file)])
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


def fetch_devices_live(user: str, key: str) -> Tuple[List[CatalogDevice], str]:
    """Fetch live BrowserStack Espresso + XCUITest device catalogs with fallback."""
    merged: List[CatalogDevice] = []
    seen: Set[str] = set()
    sources: List[str] = []
    for plat, primary in (("ios", XCUITEST_DEVICES_URL), ("android", ESPRESSO_DEVICES_URL)):
        got: List[CatalogDevice] = []
        for url in (primary, DEVICES_FALLBACK_URL):
            code, body = _curl_call("GET", url, user, key, timeout=60, use_auth=True)
            if code == 200 and body.strip():
                try:
                    parsed = parse_devices_catalog(json.loads(body), platform_filter=plat)
                    if parsed:
                        got = parsed
                        sources.append(url)
                        break
                except ValueError:
                    continue
        for d in got:
            norm = f"{d.platform}:{normalize_device_key(d.device_key)}"
            if norm not in seen:
                seen.add(norm)
                merged.append(d)
    if not merged:
        raise RuntimeError("Failed to fetch any live BrowserStack devices.")
    return merged, ", ".join(dict.fromkeys(sources))


def _download_asset(url: str, out_file: pathlib.Path, user: str, key: str) -> bool:
    clean = url.split("#", 1)[0]
    use_auth = "browserstack.com" in urllib.parse.urlparse(clean).netloc
    for attempt in range(1, 4):
        code, _ = _curl_call("GET", clean, user, key, out_file=out_file, timeout=240, use_auth=use_auth)
        if code == 200 and out_file.exists() and out_file.stat().st_size > 1024:
            return True
        code2, _ = _curl_call("GET", clean, user, key, out_file=out_file, timeout=240, use_auth=not use_auth)
        if code2 == 200 and out_file.exists() and out_file.stat().st_size > 1024:
            return True
        time.sleep(3 * attempt)
    return False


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
            f"Upload to {api_base}/{endpoint} failed (HTTP {code}): {sanitize_text(body, user, key)[:400]}"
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
                    cp = dict(tc)
                    if cls_name and not cp.get("class"):
                        cp["class"] = cls_name
                    out.append(cp)
        else:
            out.append(item)
    return out


def _parse_video_fragment(url: str) -> Optional[Tuple[float, float]]:
    m = re.search(r"#t=(\d+(?:\.\d+)?)(?:,(\d+(?:\.\d+)?))?", url)
    if not m:
        return None
    t0 = float(m.group(1))
    t1 = float(m.group(2)) if m.group(2) else t0 + 15.0
    return t0, t1


def _probe_video_duration(mp4_path: pathlib.Path) -> float:
    proc = subprocess.run(
        [
            "ffprobe",
            "-v",
            "error",
            "-show_entries",
            "format=duration",
            "-of",
            "default=noprint_wrappers=1:nokey=1",
            str(mp4_path),
        ],
        capture_output=True,
        text=True,
    )
    try:
        return float(proc.stdout.strip())
    except ValueError:
        return 0.0


def _extract_video_frame(mp4_path: pathlib.Path, ts_sec: float, out_png: pathlib.Path) -> bool:
    target = max(0.0, ts_sec)
    coarse = max(0.0, target - 10.0)
    fine = target - coarse
    cmd = ["ffmpeg", "-y", "-v", "error"]
    if coarse > 0.0:
        cmd.extend(["-ss", f"{coarse:.2f}"])
    cmd.extend(["-i", str(mp4_path)])
    if fine > 0.0:
        cmd.extend(["-ss", f"{fine:.2f}"])
    cmd.extend(["-frames:v", "1", str(out_png)])
    proc = subprocess.run(cmd, capture_output=True, text=True)
    return proc.returncode == 0 and out_png.exists() and out_png.stat().st_size > 512


def _match_receipt_to_tc(rec: Mapping[str, Any], idx: int, tcs: Sequence[Mapping[str, Any]]) -> Optional[Mapping[str, Any]]:
    if not tcs:
        return None
    suite = str(rec.get("suite") or "").lower()
    mapping = (
        ("loading_gallery", ("loadinggallery", "loading_gallery", "flowyloading")),
        ("fox_seal", ("foxwaxseal", "16x6", "sculptor")),
        ("unified_studio_rail", ("unifiedstudiorail", "studiorail")),
        ("fresh_styles", ("freshstyles", "darkvslight")),
        ("customize_sheet", ("customizeappsheet", "customize")),
    )
    for key, needles in mapping:
        if key in suite:
            for tc in tcs:
                nm = str(tc.get("name") or tc.get("test") or "").lower()
                if any(n in nm for n in needles):
                    return tc
    return tcs[idx] if 0 <= idx < len(tcs) else None


def measure_active_screen_luma(img: DecodedImage) -> Tuple[float, float]:
    """Measure Rec.709 luminance over the active screen area, excluding black video pillarboxes."""
    buf = img.rgb
    w, h = img.width, img.height
    x0, x1 = 0, w - 1
    y0, y1 = 0, h - 1
    # Detect horizontal black pillarbox bars (common in BrowserStack square Android MP4s)
    mid_ys = [h // 4, h // 2, (3 * h) // 4]
    while x0 < w // 3:
        if any(
            max(buf[(y * w + x0) * 3], buf[(y * w + x0) * 3 + 1], buf[(y * w + x0) * 3 + 2]) > 10
            for y in mid_ys
        ):
            break
        x0 += 1
    while x1 > (2 * w) // 3:
        if any(
            max(buf[(y * w + x1) * 3], buf[(y * w + x1) * 3 + 1], buf[(y * w + x1) * 3 + 2]) > 10
            for y in mid_ys
        ):
            break
        x1 -= 1
    if x1 - x0 < w // 5:
        x0, x1 = 0, w - 1

    sx = max(1, (x1 - x0) // 48)
    sy = max(1, (y1 - y0) // 72)
    sum_y = 0.0
    sum_y2 = 0.0
    n = 0
    for y in range(y0, y1 + 1, sy):
        row_off = y * w * 3
        for x in range(x0, x1 + 1, sx):
            o = row_off + x * 3
            luma = (0.2126 * buf[o] + 0.7152 * buf[o + 1] + 0.0722 * buf[o + 2]) / 255.0
            sum_y += luma
            sum_y2 += luma * luma
            n += 1
    if n == 0:
        return 0.5, 0.0
    mean = sum_y / n
    var = max(0.0, (sum_y2 / n) - mean * mean)
    return round(mean, 4), round(math.sqrt(var), 4)


def extract_aligned_milestone_frames(
    mp4_path: pathlib.Path,
    tcs: Sequence[Mapping[str, Any]],
    receipts: Sequence[Mapping[str, Any]],
    shots_dir: pathlib.Path,
    dur: float,
) -> List[pathlib.Path]:
    """Align receipt `elapsed_sec` milestones strictly within each test's BrowserStack `#t=t0,t1` window."""
    extracted: List[pathlib.Path] = []
    for idx, rec in enumerate(receipts):
        milestones = [m for m in (rec.get("milestones") or []) if isinstance(m, dict)]
        if not milestones:
            continue
        tc = _match_receipt_to_tc(rec, idx, tcs)
        frag = _parse_video_fragment(str(tc.get("video") or "")) if tc else None
        max_rel = max(float(m.get("elapsed_sec", 0.0)) for m in milestones)
        base_t = frag[0] if frag else 0.0
        if frag and dur > 1.0:
            t0_f, t1_f = frag
            seg_start = max(0.0, t0_f - 1.5)
            seg_end = min(dur, max(t1_f + 1.5, t0_f + max_rel + 2.0))
            seg_len = max(1.0, seg_end - seg_start)
            coarse = max(0.0, seg_start - 10.0)
            fine = seg_start - coarse
            with tempfile.TemporaryDirectory(prefix="sw_w9_align_") as td:
                td_p = pathlib.Path(td)
                cmd = ["ffmpeg", "-y", "-v", "error"]
                if coarse > 0.0:
                    cmd.extend(["-ss", f"{coarse:.2f}"])
                cmd.extend(["-i", str(mp4_path)])
                if fine > 0.0:
                    cmd.extend(["-ss", f"{fine:.2f}"])
                cmd.extend(["-t", f"{seg_len:.2f}", "-vf", "fps=2,scale=96:-1", str(td_p / "f_%04d.png")])
                proc = subprocess.run(cmd, capture_output=True, text=True)
                grid: List[Tuple[float, float]] = []
                if proc.returncode == 0:
                    for fp in sorted(td_p.glob("f_*.png")):
                        try:
                            grid.append(measure_active_screen_luma(decode_png_bytes(fp.read_bytes())))
                        except Exception:
                            grid.append((0.5, 0.0))
                if grid:
                    lo = max(0.0, t0_f - 1.0)
                    hi = max(lo, min(seg_end - max_rel, t1_f - max_rel + 1.0))
                    best_score = 1e9
                    best_base = t0_f
                    cand = lo
                    while cand <= hi + 0.01:
                        score = 0.0
                        for m in milestones:
                            m_rel = float(m.get("elapsed_sec", 0.0))
                            gi = max(0, min(len(grid) - 1, int(round(((cand + m_rel) - seg_start) * 2.0))))
                            my, sy = grid[gi]
                            ty = float(m.get("mean_luminance", 0.5))
                            ts_std = float(m.get("std_luminance", 0.15))
                            score += abs(my - ty) + 0.75 * abs(sy - ts_std)
                            if sy < 0.04 and ts_std >= 0.08:
                                score += 0.60
                        if score < best_score:
                            best_score = score
                            best_base = cand
                        cand += 0.5
                    base_t = best_base
        for ms in milestones:
            ms_name = slugify(str(ms.get("name") or "milestone"))
            raw_ts = base_t + float(ms.get("elapsed_sec", 0.0))
            if frag:
                ts = min(max(frag[0], raw_ts), min(dur - 0.2, frag[1] + 0.5))
            else:
                ts = min(max(0.4, raw_ts), max(0.4, dur - 0.25)) if dur > 0 else raw_ts
            out_png = shots_dir / f"{ms_name}.png"
            if _extract_video_frame(mp4_path, ts, out_png):
                extracted.append(out_png)
    return extracted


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


def _build_device_record(
    *,
    slot: Mapping[str, Any],
    device_key: str,
    build_id: Optional[str],
    session_id: Optional[str],
    dashboard_url: Optional[str],
    session_status: str,
    tcs: Sequence[Mapping[str, Any]],
    parsed_logs: Mapping[str, Any],
    screenshot_paths: Sequence[pathlib.Path],
) -> Dict[str, Any]:
    w9_list = list(parsed_logs.get("wave9_receipts") or [])
    w7_list = list(parsed_logs.get("wave7_receipts") or [])
    tc_rows: List[Dict[str, Any]] = []
    tc_pass = 0
    w7_tcs_pass = 0
    w7_tcs_total = 0
    for tc in tcs:
        nm = str(tc.get("name") or tc.get("test") or "unknown")
        cls_nm = str(tc.get("class") or "")
        st = str(tc.get("status") or "unknown").lower()
        if st == "passed":
            tc_pass += 1
        if "wave7" in cls_nm.lower() or (
            "wave9" not in cls_nm.lower()
            and ("unifiedstudiorail" in nm.lower() or "darkvslight" in nm.lower() or "customizeappsheet" in nm.lower())
        ):
            w7_tcs_total += 1
            if st == "passed":
                w7_tcs_pass += 1
        tc_rows.append({"class": cls_nm, "name": nm, "status": st})

    merged_assertions: Dict[str, Any] = {}
    for r in w9_list:
        a = r.get("assertions")
        if isinstance(a, dict):
            merged_assertions.update(a)

    shot_audits: List[Dict[str, Any]] = []
    for sp in sorted(set(screenshot_paths)):
        if sp.is_file():
            try:
                img = decode_png_bytes(sp.read_bytes())
                my, sy = measure_image_luma(img)
                shot_audits.append(
                    {
                        "file": sp.name,
                        "path": str(sp),
                        "width": img.width,
                        "height": img.height,
                        "mean_luminance": my,
                        "std_luminance": sy,
                        "non_blank": sy >= 0.015,
                    }
                )
            except Exception as exc:
                shot_audits.append({"file": sp.name, "path": str(sp), "error": str(exc), "non_blank": False})

    return {
        "slot_id": slot.get("slot_id"),
        "platform": slot.get("platform"),
        "role": slot.get("role"),
        "form_factor": slot.get("form_factor"),
        "include_wave7_regression": bool(slot.get("include_wave7_regression")),
        "device_key": device_key,
        "build_id": build_id,
        "session_id": session_id,
        "dashboard_url": dashboard_url,
        "session_status": session_status,
        "testcases_passed": tc_pass,
        "testcases_total": len(tcs),
        "testcases": tc_rows,
        "wave7_regression_passed": w7_tcs_pass,
        "wave7_regression_total": w7_tcs_total,
        "wave9_receipts_count": len(w9_list),
        "wave7_receipts_count": len(w7_list),
        "ambient_egress_bytes": parsed_logs.get("ambient_egress_bytes"),
        "zero_egress_verified": bool(parsed_logs.get("zero_egress_verified")),
        "assertions": merged_assertions,
        "screenshot_paths": [str(p) for p in sorted(set(screenshot_paths)) if p.is_file()],
        "screenshot_audits": shot_audits,
    }


def plan_execution_batches(
    resolved_slots: Sequence[Mapping[str, Any]],
    platform: str,
    batch_size: int = MAX_CONCURRENT_SESSIONS,
) -> List[Tuple[List[Mapping[str, Any]], bool]]:
    """Group runnable slots into concurrency-safe batches (<= 2), separating Wave7+Wave9 iPhone 16e."""
    step = max(1, min(int(batch_size), MAX_CONCURRENT_SESSIONS))
    runnable = [s for s in resolved_slots if s.get("platform") == platform and s.get("resolved_device")]
    w7_slots = [s for s in runnable if s.get("include_wave7_regression")]
    std_slots = [s for s in runnable if not s.get("include_wave7_regression")]
    batches: List[Tuple[List[Mapping[str, Any]], bool]] = []
    for start in range(0, len(w7_slots), step):
        batches.append((w7_slots[start : start + step], True))
    for start in range(0, len(std_slots), step):
        batches.append((std_slots[start : start + step], False))
    return batches


def execute_live_platform(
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
    """Upload binaries and run Wave 9 live visual capture sessions in batches <= 2."""
    plat = platform.strip().lower()
    if plat not in ("android", "ios"):
        raise ValueError(f"Unsupported platform: {platform}")
    api_base = ESPRESSO_API if plat == "android" else XCUITEST_API
    batches = plan_execution_batches(resolved_slots, plat, batch_size=batch_size)
    if not batches:
        return [], []

    app_url = _upload_bs_file(api_base, "app", app_artifact, "app_url", user, key)
    suite_url = _upload_bs_file(api_base, "test-suite", test_artifact, "test_suite_url", user, key)

    builds_meta: List[Dict[str, Any]] = []
    records: List[Dict[str, Any]] = []

    for b_idx, (batch_slots, include_wave7) in enumerate(batches, 1):
        batch_devs = [str(s["resolved_device"]) for s in batch_slots]
        payload: Dict[str, Any] = {
            "app": app_url,
            "testSuite": suite_url,
            "devices": batch_devs,
            "deviceLogs": True,
            "video": True,
            "networkLogs": False,
            "project": f"Selfware-v0.9.17-Wave9-VisualCraft-{plat.upper()}",
            "buildTag": f"wave9-{plat}-b{b_idx}{'-w7fix' if include_wave7 else ''}",
        }
        if plat == "android":
            payload["class"] = list(ANDROID_WAVE9_CLASSES)
        else:
            payload["only-testing"] = list(
                IOS_WAVE7_AND_WAVE9_ONLY_TESTING if include_wave7 else IOS_WAVE9_ONLY_TESTING
            )

        print(f"[launch] {plat} batch {b_idx} (wave7={include_wave7}): {batch_devs}", flush=True)
        code, body = _curl_call("POST", f"{api_base}/build", user, key, json_body=payload, timeout=120)
        resp = json.loads(body) if body.strip() else {}
        build_id = resp.get("build_id")
        if code not in (200, 201) or not build_id:
            err_msg = sanitize_text(body, user, key)[:400]
            builds_meta.append(
                {
                    "batch": b_idx,
                    "platform": plat,
                    "include_wave7_regression": include_wave7,
                    "build_id": None,
                    "status": "launch_failed",
                    "devices": batch_devs,
                    "error": f"HTTP {code}: {err_msg}",
                }
            )
            for sl in batch_slots:
                records.append(
                    _build_device_record(
                        slot=sl,
                        device_key=str(sl["resolved_device"]),
                        build_id=None,
                        session_id=None,
                        dashboard_url=None,
                        session_status="launch_failed",
                        tcs=[],
                        parsed_logs={},
                        screenshot_paths=[],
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
                build_json["status"] = "timedout"
                break

        print(f"[done]   {plat} batch {b_idx} build_id={build_id} status={build_json.get('status')}", flush=True)
        builds_meta.append(
            {
                "batch": b_idx,
                "platform": plat,
                "include_wave7_regression": include_wave7,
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
            shots_dir = dev_dir / "screenshots"
            shots_dir.mkdir(parents=True, exist_ok=True)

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
            parsed = parse_wave9_logs(log_bodies)

            pulled_shots: List[pathlib.Path] = []
            direct_urls: List[str] = []
            video_url = detail.get("video") or detail.get("video_url")
            for tc in tcs:
                if not video_url and isinstance(tc.get("video"), str):
                    video_url = tc["video"]
                if isinstance(tc.get("screenshots"), list):
                    for su in tc["screenshots"]:
                        if isinstance(su, str) and su.startswith("http"):
                            direct_urls.append(su)
            for idx_s, su in enumerate(direct_urls, 1):
                out_p = shots_dir / f"bs_direct_{idx_s:02d}.png"
                if _download_asset(su, out_p, user, key):
                    pulled_shots.append(out_p)

            if isinstance(video_url, str) and video_url.startswith("http"):
                mp4_path = dev_dir / "session_video.mp4"
                if _download_asset(video_url, mp4_path, user, key):
                    dur = _probe_video_duration(mp4_path)
                    all_receipts = list(parsed.get("wave9_receipts") or []) + list(parsed.get("wave7_receipts") or [])
                    pulled_shots.extend(
                        extract_aligned_milestone_frames(mp4_path, tcs, all_receipts, shots_dir, dur)
                    )
                    if not pulled_shots and dur > 1.0:
                        for tc_i, tc in enumerate(tcs, 1):
                            frag = _parse_video_fragment(str(tc.get("video") or ""))
                            if frag:
                                mid = min(max(0.4, (frag[0] + frag[1]) * 0.5), max(0.4, dur - 0.25))
                                out_p = shots_dir / f"{tc_i:02d}_{slugify(str(tc.get('name') or tc.get('test') or 'tc'))}.png"
                                if _extract_video_frame(mp4_path, mid, out_p):
                                    pulled_shots.append(out_p)

            rec = _build_device_record(
                slot=matched_slot,
                device_key=dev_key,
                build_id=build_id,
                session_id=sid,
                dashboard_url=dash_url,
                session_status=sess_status,
                tcs=tcs,
                parsed_logs=parsed,
                screenshot_paths=pulled_shots,
            )
            (dev_dir / "parsed_receipt.json").write_text(
                sanitize_text(json.dumps({"record": rec, "parsed_logs": parsed}, indent=2), user, key) + "\n",
                encoding="utf-8",
            )
            records.append(rec)

    return builds_meta, records


# ---------------------------------------------------------------------------
# Summary JSON, Honest Markdown Report & CLI
# ---------------------------------------------------------------------------


def build_summary(
    *,
    mode: str,
    resolved_slots: Sequence[Mapping[str, Any]],
    builds: Sequence[Mapping[str, Any]],
    records: Sequence[Mapping[str, Any]],
    catalog_source: Optional[str] = None,
    contact_sheet_meta: Optional[Mapping[str, Any]] = None,
) -> Dict[str, Any]:
    ts = dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    total = len(records)
    passing = sum(1 for r in records if str(r.get("session_status", "")).lower() == "passed")
    zero_egress = sum(1 for r in records if r.get("zero_egress_verified"))
    total_shots = sum(len(r.get("screenshot_paths") or []) for r in records)

    iphone16e = next((r for r in records if r.get("slot_id") == "ios_iphone_16e"), None)
    iphone16e_w7_fix = {
        "device_key": iphone16e.get("device_key") if iphone16e else None,
        "wave7_passed": int(iphone16e.get("wave7_regression_passed") or 0) if iphone16e else 0,
        "wave7_total": int(iphone16e.get("wave7_regression_total") or 0) if iphone16e else 0,
        "verified_3_of_3_pass": bool(
            iphone16e
            and int(iphone16e.get("wave7_regression_total") or 0) >= 3
            and int(iphone16e.get("wave7_regression_passed") or 0) == int(iphone16e.get("wave7_regression_total") or 0)
        ),
    }

    trust_state = (
        "live_real_device_verified"
        if (mode == "live" and total > 0 and passing == total and zero_egress == total)
        else ("live_partial_or_failed" if mode == "live" else "dry_run_plan_only")
    )

    return {
        "schema_version": SCHEMA_VERSION,
        "wave": WAVE_NAME,
        "timestamp_utc": ts,
        "mode": mode,
        "trust_state": trust_state,
        "catalog_source": catalog_source,
        "concurrency_limit": MAX_CONCURRENT_SESSIONS,
        "devices_total": total,
        "devices_passing": passing,
        "devices_zero_egress_verified": zero_egress,
        "all_devices_zero_egress_verified": (total > 0 and zero_egress == total),
        "total_screenshots_pulled": total_shots,
        "iphone16e_wave7_scroll_fix": iphone16e_w7_fix,
        "contact_sheet": dict(contact_sheet_meta) if contact_sheet_meta else None,
        "device_resolution": list(resolved_slots),
        "builds": list(builds),
        "devices": list(records),
    }


def render_report_markdown(summary: Mapping[str, Any], visual_notes: Optional[str] = None) -> str:
    lines: List[str] = [
        "# BrowserStack Wave 9 Live Real-Device Visual Craft Verification Report",
        "",
        f"- **Schema:** `{summary.get('schema_version')}`",
        f"- **Mode / Trust State:** `{summary.get('mode')}` / `{summary.get('trust_state')}`",
        f"- **Timestamp (UTC):** `{summary.get('timestamp_utc')}`",
        f"- **Concurrency Cap:** `batch_size <= {summary.get('concurrency_limit')}`",
        f"- **Devices Passing:** `{summary.get('devices_passing')}/{summary.get('devices_total')}`",
        f"- **Strict 0 B Ambient Egress:** `{summary.get('devices_zero_egress_verified')}/{summary.get('devices_total')}`",
        f"- **Physical Device Screenshots Pulled:** `{summary.get('total_screenshots_pulled')}`",
        "",
    ]

    w7 = summary.get("iphone16e_wave7_scroll_fix") or {}
    lines.extend(
        [
            "## iPhone 16e (iOS 18.3) Wave 7 Modal-Sheet Scroll Fix",
            "",
            f"- **Device:** `{w7.get('device_key') or 'pending'}`",
            f"- **Wave 7 Result:** `{w7.get('wave7_passed', 0)}/{w7.get('wave7_total', 0)}` "
            f"(`verified_3_of_3_pass={w7.get('verified_3_of_3_pass')}`)",
            "",
            "## Real-Device Matrix Results",
            "",
            "| Platform | Device | Status | Testcases | 0 B Egress | Flowy Canvases | Fox Seal & Silicon Badge | 16x6 Styles/Materials | Shots | Build / Session |",
            "|---|---|---|---|---|---|---|---|---|---|",
        ]
    )
    for rec in summary.get("devices") or []:
        a = rec.get("assertions") or {}
        plat = str(rec.get("platform") or "").upper()
        dev = str(rec.get("device_key") or "unknown")
        st = str(rec.get("session_status") or "unknown").upper()
        tcs = f"{rec.get('testcases_passed', 0)}/{rec.get('testcases_total', 0)}"
        eg = "0 B PASS" if rec.get("zero_egress_verified") else f"{rec.get('ambient_egress_bytes')} B"
        canv = f"{a.get('loading_canvases_verified_count', '-')}/6"
        fox = f"{a.get('fox_wax_seal_wire_id', '-')} / {a.get('silicon_motion_signature', '-')}"
        sm = f"{a.get('palettes_verified_count', '-')}/16 + {a.get('surface_materials_verified_count', '-')}/6"
        shots_n = len(rec.get("screenshot_paths") or [])
        bid = str(rec.get("build_id") or "-")[:10]
        sid = str(rec.get("session_id") or "-")[:10]
        lines.append(f"| {plat} | {dev} | {st} | {tcs} | {eg} | {canv} | `{fox}` | {sm} | {shots_n} | `{bid}` / `{sid}` |")

    lines.extend(["", "## BrowserStack Builds", ""])
    for b in summary.get("builds") or []:
        lines.append(
            f"- **Batch {b.get('batch')} ({str(b.get('platform') or '').upper()})**: "
            f"build_id=`{b.get('build_id')}`, status=`{b.get('status')}`, devices=`{b.get('devices')}`, "
            f"url={b.get('dashboard_url') or 'n/a'}"
        )

    cs = summary.get("contact_sheet") or {}
    if cs.get("path"):
        lines.extend(
            [
                "",
                "## Visual Contact Sheet",
                "",
                f"- Path: `{cs.get('path')}` ({cs.get('width')}x{cs.get('height')} px, sha256 `{str(cs.get('sha256') or '')[:16]}...`)",
            ]
        )

    if visual_notes:
        lines.extend(["", "## Manual Visual Ground-Truth Audit", "", visual_notes])
    return "\n".join(lines) + "\n"


def parse_args(argv: Optional[Sequence[str]] = None) -> argparse.Namespace:
    p = argparse.ArgumentParser(description="BrowserStack Wave 9 Live Real-Device Visual Craft Verifier")
    p.add_argument("--dry-run", action="store_true", help="Emit honest plan, summary, report & contact sheet without BrowserStack calls.")
    p.add_argument("--execute-ios", action="store_true", help="Run live iOS XCUITest v2 Wave 9 + iPhone 16e Wave 7 fix.")
    p.add_argument("--execute-android", action="store_true", help="Run live Android Espresso v2 Wave 9 suite.")
    p.add_argument("--execute-all", action="store_true", help="Run both live iOS and live Android Wave 9 sweeps.")
    p.add_argument("--batch-size", type=int, default=MAX_CONCURRENT_SESSIONS, help="Max concurrent sessions (clamped to <= 2).")
    p.add_argument("--android-apk", type=pathlib.Path, default=DEFAULT_ANDROID_APK)
    p.add_argument("--android-test-apk", type=pathlib.Path, default=DEFAULT_ANDROID_TEST_APK)
    p.add_argument("--ios-ipa", type=pathlib.Path, default=DEFAULT_IOS_IPA)
    p.add_argument("--ios-runner-zip", type=pathlib.Path, default=DEFAULT_IOS_RUNNER_ZIP)
    p.add_argument("--output-dir", type=pathlib.Path, default=DEFAULT_OUTPUT_DIR)
    p.add_argument("--mcp-config", type=pathlib.Path, default=None)
    return p.parse_args(argv)


def main(argv: Optional[Sequence[str]] = None) -> int:
    args = parse_args(argv)
    run_ios = bool(args.execute_ios or args.execute_all)
    run_android = bool(args.execute_android or args.execute_all)
    live = run_ios or run_android
    batch_size = max(1, min(int(args.batch_size), MAX_CONCURRENT_SESSIONS))
    args.output_dir.mkdir(parents=True, exist_ok=True)

    if not live:
        resolved = resolve_device_slots(TARGET_DEVICE_SLOTS, None, allow_unverified=True)
        records = [
            _build_device_record(
                slot=sl,
                device_key=str(sl["resolved_device"]),
                build_id=None,
                session_id=None,
                dashboard_url=None,
                session_status="planned",
                tcs=[],
                parsed_logs={},
                screenshot_paths=[],
            )
            for sl in resolved
        ]
        sheet_meta = render_visual_contact_sheet(
            records, args.output_dir / "wave9_real_device_visual_contact_sheet.png", mode="dry-run"
        )
        summary = build_summary(
            mode="dry-run",
            resolved_slots=resolved,
            builds=[],
            records=records,
            catalog_source="offline_plan",
            contact_sheet_meta=sheet_meta,
        )
        (args.output_dir / "summary.json").write_text(json.dumps(summary, indent=2) + "\n", encoding="utf-8")
        (args.output_dir / "report.md").write_text(render_report_markdown(summary), encoding="utf-8")
        print(f"[dry-run] Wrote summary.json, report.md, and contact sheet to {args.output_dir}", flush=True)
        return 0

    cfg_paths = (args.mcp_config,) if args.mcp_config else DEFAULT_MCP_CONFIG_PATHS
    user, key = load_browserstack_credentials(cfg_paths)
    catalog, catalog_source = fetch_devices_live(user, key)
    selected_slots = [
        s
        for s in TARGET_DEVICE_SLOTS
        if (s.platform == "ios" and run_ios) or (s.platform == "android" and run_android)
    ]
    resolved = resolve_device_slots(selected_slots, catalog, allow_unverified=False)

    if run_ios:
        b_ios, r_ios = execute_live_platform(
            platform="ios",
            app_artifact=args.ios_ipa,
            test_artifact=args.ios_runner_zip,
            resolved_slots=resolved,
            output_dir=args.output_dir,
            user=user,
            key=key,
            batch_size=batch_size,
        )
        (args.output_dir / "ios_results.json").write_text(
            sanitize_text(
                json.dumps(
                    {
                        "platform": "ios",
                        "resolved_slots": [s for s in resolved if s.get("platform") == "ios"],
                        "builds": b_ios,
                        "records": r_ios,
                    },
                    indent=2,
                ),
                user,
                key,
            )
            + "\n",
            encoding="utf-8",
        )
    if run_android:
        b_and, r_and = execute_live_platform(
            platform="android",
            app_artifact=args.android_apk,
            test_artifact=args.android_test_apk,
            resolved_slots=resolved,
            output_dir=args.output_dir,
            user=user,
            key=key,
            batch_size=batch_size,
        )
        (args.output_dir / "android_results.json").write_text(
            sanitize_text(
                json.dumps(
                    {
                        "platform": "android",
                        "resolved_slots": [s for s in resolved if s.get("platform") == "android"],
                        "builds": b_and,
                        "records": r_and,
                    },
                    indent=2,
                ),
                user,
                key,
            )
            + "\n",
            encoding="utf-8",
        )

    merged_resolved: List[Dict[str, Any]] = []
    builds: List[Dict[str, Any]] = []
    records: List[Dict[str, Any]] = []
    for fname in ("ios_results.json", "android_results.json"):
        fp = args.output_dir / fname
        if fp.is_file():
            blob = json.loads(fp.read_text(encoding="utf-8"))
            merged_resolved.extend(blob.get("resolved_slots") or [])
            builds.extend(blob.get("builds") or [])
            records.extend(blob.get("records") or [])
    if not merged_resolved:
        merged_resolved = list(resolved)

    sheet_meta = render_visual_contact_sheet(
        records, args.output_dir / "wave9_real_device_visual_contact_sheet.png", mode="live"
    )
    summary = build_summary(
        mode="live",
        resolved_slots=merged_resolved,
        builds=builds,
        records=records,
        catalog_source=catalog_source,
        contact_sheet_meta=sheet_meta,
    )
    (args.output_dir / "summary.json").write_text(
        sanitize_text(json.dumps(summary, indent=2), user, key) + "\n", encoding="utf-8"
    )
    (args.output_dir / "report.md").write_text(
        sanitize_text(render_report_markdown(summary), user, key), encoding="utf-8"
    )
    print(
        f"[complete] {summary['devices_passing']}/{summary['devices_total']} PASS | "
        f"0 B egress {summary['devices_zero_egress_verified']}/{summary['devices_total']} | "
        f"shots={summary['total_screenshots_pulled']}",
        flush=True,
    )
    return 0 if (summary["devices_total"] > 0 and summary["devices_passing"] == summary["devices_total"]) else 1


if __name__ == "__main__":
    raise SystemExit(main())
