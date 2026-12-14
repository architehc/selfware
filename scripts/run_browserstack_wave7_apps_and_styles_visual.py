#!/usr/bin/env python3
"""BrowserStack Wave 7 Real-Device Visual Validation Harness & Automated PNG Defect Auditor.

Validates Fresh Styles (16x6 Dark/Light palettes), Studios #7-#10 (Automation Dataflow,
Vision Self-Maintenance, Hardware Experiment Lab, Sovereign SaaS & Cowork), Live UI
Sculptor / Customize sheet, and strict 0 B external cloud egress across fresh physical
Android and iOS silicon via BrowserStack App Automate Espresso v2 and XCUITest v2.

Key capabilities (100% Python 3.9+ stdlib only — bare `--without-pip` venv safe):
  1. Expanded Real-Device Target Matrix across flagship, compact, foldable, budget,
     tablet, and fresh OEMs (Android & iOS) with dynamic availability resolution via:
       - GET /app-automate/espresso/v2/devices  (fallback: /app-automate/devices.json)
       - GET /app-automate/xcuitest/v2/devices  (fallback: /app-automate/devices.json)
     enforcing OS floors (Android >= 10, iOS >= 16) so unavailable device strings never
     abort a live sweep.
  2. Pure-Python stdlib PNG decoder (`struct` + `zlib` — zero Pillow/PIL) supporting
     color types 0/2/3/4/6, bit depths 1/2/4/8/16, all 5 PNG scanline filters, and
     Adam7 interlacing.
  3. Automated Visual Quality Auditor:
       - Blank / solid-color crash screen detector (luminance variance, dominant bucket,
         edge activity).
       - Status-bar top-band WCAG contrast auditor (catches white-on-white Light-mode
         and dark-on-dark Dark-mode regressions automatically).
       - Fresh Styles Dark-vs-Light palette luminance differentiation check
         (requires Delta Y >= 0.25, e.g. `dieter_industrial` vs `nordic_frost` /
         `eink_monochrome`).
       - Cross-studio visual diversity detector (catches frozen/stuck studio tabs).
       - Strict `0 B` external cloud TX egress verification from Android TrafficStats
         logs, iOS `SELFWARE_IOS_VISUAL_E2E_RECEIPT`, and `WAVE7_VISUAL_RECEIPT`.
  4. Honest Failure Harvester emitting PII-free FunctionGemma RSI counterexample JSONL
     rows (`rsi_counterexamples.jsonl`) alongside `summary.json` and `report.md`.
  5. Strict credential hygiene: reads `BROWSERSTACK_USERNAME` / `BROWSERSTACK_ACCESS_KEY`
     (or `BS_USER` / `BS_KEY` aliases) exclusively from environment variables, passes
     auth securely, and redacts all credentials/tokens from every written artifact.

Modes:
  --dry-run            Resolve target device matrix and emit honest plan + summary/report.
  --audit-dir <dir>    Audit local per-device PNG screenshots + logs hermetically offline.
  --execute-android    Upload APK + androidTest APK and run live Espresso v2 Wave 7 sweep.
  --execute-ios        Upload IPA + XCUITest Runner ZIP and run live XCUITest v2 Wave 7 sweep.
"""

from __future__ import annotations

import argparse
import tempfile
import base64
from dataclasses import dataclass, field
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
import zlib
from typing import Any, Callable, Dict, Iterable, List, Optional, Sequence, Set, Tuple

SCHEMA_VERSION = "selfware-bs-wave7-apps-styles-visual/1.0"
WAVE_NAME = "wave7_apps_and_styles_visual"

ESPRESSO_API = "https://api-cloud.browserstack.com/app-automate/espresso/v2"
XCUITEST_API = "https://api-cloud.browserstack.com/app-automate/xcuitest/v2"
ESPRESSO_DEVICES_URL = f"{ESPRESSO_API}/devices"
XCUITEST_DEVICES_URL = f"{XCUITEST_API}/devices"
DEVICES_FALLBACK_URL = "https://api-cloud.browserstack.com/app-automate/devices.json"

MIN_ANDROID_OS_MAJOR = 10
MIN_IOS_OS_MAJOR = 16

DEFAULT_ANDROID_TEST_CLASSES: Tuple[str, ...] = (
    "design.selfware.substrate.Wave7AppsAndStylesVisualE2ETest",
)
DEFAULT_IOS_ONLY_TESTING: Tuple[str, ...] = (
    "SelfwareSubstrateRealDeviceUITests/Wave7AppsAndStylesRealDeviceUITests",
)

# Palette classification tokens (filename / milestone / receipt wire IDs).
DARK_STYLE_TOKENS: Tuple[str, ...] = (
    "dieter_industrial",
    "midnight_emerald",
    "oled_focus",
    "solar_amber",
    "obsidian",
    "cyber_noir",
    "studio_carbon",
    "terminal_night",
    "velvet_dusk",
    "style_dark",
    "theme_dark",
    "dark_mode",
    "palette_dark",
)
LIGHT_STYLE_TOKENS: Tuple[str, ...] = (
    "nordic_frost",
    "eink_monochrome",
    "e_ink_monochrome",
    "warm_paper",
    "high_legibility",
    "tactile_play",
    "swiss_finance",
    "calm_timeline",
    "brutalist_ink",
    "material_you_seed",
    "kyoto_washi",
    "bauhaus_ivory",
    "style_light",
    "theme_light",
    "light_mode",
    "palette_light",
)

STUDIO_TOKENS: Tuple[Tuple[str, Tuple[str, ...]], ...] = (
    ("live_ui_sculptor", ("live_ui_sculptor", "sculptor", "customize")),
    ("automation_dataflow", ("automation_dataflow", "dataflow", "sadg")),
    ("vision_self_maintenance", ("vision_self_maintenance", "vision_studio", "mirage", "vsm")),
    ("hardware_experiment_lab", ("hardware_experiment_lab", "hardware_lab", "hw_lab", "experiment_lab")),
    ("sovereign_saas_cowork", ("sovereign_saas_cowork", "sovereign_saas", "saas_cowork", "cowork")),
    ("pq_wallet_percolator_publish", ("pq_wallet", "percolator", "publish")),
    ("markdown_context_workspace", ("markdown_context", "markdown", "intent_tab")),
    ("offline_stt_voice", ("offline_stt", "voice_stt", "whisper_stt", "stt_panel")),
)

# Brand & form-factor classification rules matching browserstack_brand_coverage_planner.py.
BRAND_RULES: Tuple[Tuple[str, re.Pattern[str]], ...] = (
    ("Apple", re.compile(r"\b(?:apple|iphone|ipad|ipod)\b", re.IGNORECASE)),
    ("Honor", re.compile(r"\bhonor\b", re.IGNORECASE)),
    ("Huawei", re.compile(r"\bhuawei\b", re.IGNORECASE)),
    ("Redmi", re.compile(r"\bredmi\b", re.IGNORECASE)),
    ("Poco", re.compile(r"\bpoco\b", re.IGNORECASE)),
    ("Xiaomi", re.compile(r"\b(?:xiaomi|mi\s+\d|mix\s+(?:fold|flip))\b", re.IGNORECASE)),
    ("OnePlus", re.compile(r"\bone\s*plus\b", re.IGNORECASE)),
    ("Motorola", re.compile(r"\b(?:motorola|moto\b|razr)\b", re.IGNORECASE)),
    ("Google", re.compile(r"\b(?:google|pixel)\b", re.IGNORECASE)),
    ("Samsung", re.compile(r"\b(?:samsung|galaxy)\b", re.IGNORECASE)),
    ("Realme", re.compile(r"\brealme\b", re.IGNORECASE)),
    ("Oppo", re.compile(r"\boppo\b", re.IGNORECASE)),
    ("Vivo", re.compile(r"\b(?:vivo|iqoo)\b", re.IGNORECASE)),
    ("Nothing", re.compile(r"\bnothing\b", re.IGNORECASE)),
    ("Sony", re.compile(r"\b(?:sony|xperia)\b", re.IGNORECASE)),
    ("Asus", re.compile(r"\b(?:asus|zenfone|rog\s+phone)\b", re.IGNORECASE)),
)

FOLDABLE_PATTERNS: Tuple[re.Pattern[str], ...] = (
    re.compile(r"\bfold\b", re.IGNORECASE),
    re.compile(r"\bflip\b", re.IGNORECASE),
    re.compile(r"\brazr\b", re.IGNORECASE),
    re.compile(r"\bone\s*plus\s+open\b", re.IGNORECASE),
    re.compile(r"\bfind\s+n\d*\b", re.IGNORECASE),
    re.compile(r"\bmate\s+x[st\d]*\b", re.IGNORECASE),
    re.compile(r"\bmagic\s+v[s\d]*\b", re.IGNORECASE),
)

TABLET_PATTERNS: Tuple[re.Pattern[str], ...] = (
    re.compile(r"\bipad\b", re.IGNORECASE),
    re.compile(r"\btab\b", re.IGNORECASE),
    re.compile(r"\btablet\b", re.IGNORECASE),
    re.compile(r"\bmatepad\b", re.IGNORECASE),
    re.compile(r"\b(?:xiaomi|redmi|oppo|vivo|oneplus|honor|lenovo|realme)\s+pad\b", re.IGNORECASE),
)

OS_VERSION_RE = re.compile(r"^\s*(\d+)(?:\.(\d+))?(?:\.(\d+))?(.*)$")
DEVICE_OS_SUFFIX_RE = re.compile(r"^(.*)-(\d+(?:\.\d+)*(?:\s+[A-Za-z0-9._-]+)?)\s*$")
WAVE7_RECEIPT_RE = re.compile(r"WAVE7_VISUAL_RECEIPT:(\{.*\})")
IOS_RECEIPT_RE = re.compile(r"SELFWARE_IOS_VISUAL_E2E_RECEIPT:(\{.*\})")
TRAFFICSTATS_RE = re.compile(r"TrafficStats\s+UID\s+TX\s+delta=(\d+)\s*B(?:\s*\(([^)]*)\))?")
EGRESS_BYTES_KV_RE = re.compile(r"\bcloud_egress_bytes\s*[:=]\s*(\d+)\b")


@dataclass(frozen=True)
class TargetDeviceSlot:
    slot_id: str
    platform: str  # "android" | "ios"
    role: str
    form_factor: str  # "foldable" | "tablet" | "phone"
    preferred: str
    fallbacks: Tuple[str, ...] = ()
    brand_hints: Tuple[str, ...] = ()
    min_os_major: int = 10


# Expanded Wave 7 Real-Device Target Matrix spanning fresh physical silicon, OEMs & form factors.
WAVE7_ANDROID_SLOTS: Tuple[TargetDeviceSlot, ...] = (
    TargetDeviceSlot(
        slot_id="android_foldable",
        platform="android",
        role="Foldable dual-pane hinge & Fresh Styles contrast",
        form_factor="foldable",
        preferred="Samsung Galaxy Z Fold 6-14.0",
        fallbacks=(
            "Samsung Galaxy Z Fold 5-13.0",
            "Google Pixel 9 Pro Fold-15.0",
            "OnePlus Open-14.0",
            "Samsung Galaxy S26 Ultra-16.0",
            "Samsung Galaxy S25 Ultra-15.0",
            "Samsung Galaxy S24 Ultra-14.0",
        ),
        brand_hints=("Samsung", "Google", "OnePlus"),
        min_os_major=12,
    ),
    TargetDeviceSlot(
        slot_id="android_flagship_google",
        platform="android",
        role="Google Tensor flagship Android 15/16/17",
        form_factor="phone",
        preferred="Google Pixel 9 Pro-15.0",
        fallbacks=(
            "Google Pixel 9 Pro XL-15.0",
            "Google Pixel 10 Pro-16.0",
            "Google Pixel 11 Pro-17.0",
            "Google Pixel 9-15.0",
        ),
        brand_hints=("Google",),
        min_os_major=14,
    ),
    TargetDeviceSlot(
        slot_id="android_fresh_oem_oneplus",
        platform="android",
        role="OnePlus OxygenOS high-refresh display",
        form_factor="phone",
        preferred="OnePlus 12R-14.0",
        fallbacks=(
            "OnePlus 13R-15.0",
            "OnePlus 11R-13.0",
        ),
        brand_hints=("OnePlus",),
        min_os_major=13,
    ),
    TargetDeviceSlot(
        slot_id="android_budget_fresh_oem",
        platform="android",
        role="Budget & fresh OEM silicon (Motorola/Xiaomi/Vivo/Oppo/Huawei)",
        form_factor="phone",
        preferred="Motorola Moto G Power-14.0",
        fallbacks=(
            "Xiaomi Redmi Note 13-14.0",
            "Vivo V30-14.0",
            "Oppo Reno 11-14.0",
            "Motorola Moto G71 5G-11.0",
            "Huawei Nova 11 SE-12.0",
            "Samsung Galaxy M32-11.0",
        ),
        brand_hints=("Motorola", "Xiaomi", "Redmi", "Vivo", "Oppo", "Huawei"),
        min_os_major=10,
    ),
    TargetDeviceSlot(
        slot_id="android_compact_phone",
        platform="android",
        role="Compact 360dp phone zero-clipping & status-bar polarity",
        form_factor="phone",
        preferred="Samsung Galaxy S24-14.0",
        fallbacks=(
            "Google Pixel 9-15.0",
            "Samsung Galaxy S25-15.0",
            "Samsung Galaxy S23-13.0",
            "Samsung Galaxy S22-12.0",
        ),
        brand_hints=("Samsung", "Google"),
        min_os_major=12,
    ),
    TargetDeviceSlot(
        slot_id="android_large_tablet",
        platform="android",
        role="Large Android tablet >=700dp 2-col/3-col Bento masonry",
        form_factor="tablet",
        preferred="Samsung Galaxy Tab S9 Ultra-14.0",
        fallbacks=(
            "Samsung Galaxy Tab S12 Plus-17.0",
            "Samsung Galaxy Tab S11-16.0",
            "Samsung Galaxy Tab S10 Plus-15.0",
            "Samsung Galaxy Tab A9 Plus-14.0",
            "Samsung Galaxy Tab S9-13.0",
            "Samsung Galaxy Tab S8-12.0",
        ),
        brand_hints=("Samsung",),
        min_os_major=12,
    ),
)

WAVE7_IOS_SLOTS: Tuple[TargetDeviceSlot, ...] = (
    TargetDeviceSlot(
        slot_id="ios_flagship_xl",
        platform="ios",
        role="Apple flagship XL Pro Max Dynamic Island & Fresh Styles",
        form_factor="phone",
        preferred="iPhone 16 Pro Max-18",
        fallbacks=(
            "iPhone 17 Pro Max-26",
            "iPhone 18 Pro Max-27",
            "iPhone 16 Pro-18",
            "iPhone 15 Pro Max-17",
        ),
        brand_hints=("Apple",),
        min_os_major=16,
    ),
    TargetDeviceSlot(
        slot_id="ios_standard",
        platform="ios",
        role="Standard 393pt iPhone iOS 17/18 baseline",
        form_factor="phone",
        preferred="iPhone 15-17",
        fallbacks=(
            "iPhone 16-18",
            "iPhone 15 Plus-17",
            "iPhone 14-18",
            "iPhone 17-26",
        ),
        brand_hints=("Apple",),
        min_os_major=16,
    ),
    TargetDeviceSlot(
        slot_id="ios_compact",
        platform="ios",
        role="Compact iPhone small-viewport HIG >=44pt touch audit (iOS >=16)",
        form_factor="phone",
        preferred="iPhone SE 2022-16",
        fallbacks=(
            "iPhone 16e-18",
            "iPhone 13-16",
            "iPhone 13-17",
            "iPhone 14-16",
            "iPhone 12-17",
        ),
        brand_hints=("Apple",),
        min_os_major=16,
    ),
    TargetDeviceSlot(
        slot_id="ios_tablet_large",
        platform="ios",
        role="Large 13-inch iPad Pro/Air Bento split-canvas & safe-area",
        form_factor="tablet",
        preferred="iPad Pro 13 2024-18",
        fallbacks=(
            "iPad Air 13 2025-18",
            "iPad Pro 13 2024-17",
            "iPad Pro 13 2024-27",
            "iPad Pro 13 2025-26",
            "iPad 10th-16",
        ),
        brand_hints=("Apple",),
        min_os_major=16,
    ),
)


# ---------------------------------------------------------------------------
# Credential Loading & Sanitization (Zero Secret Leaks)
# ---------------------------------------------------------------------------


def load_credentials_from_env() -> Tuple[str, str]:
    """Read BrowserStack credentials strictly from environment variables."""
    user = (
        os.environ.get("BROWSERSTACK_USERNAME", "").strip()
        or os.environ.get("BS_USER", "").strip()
    )
    key = (
        os.environ.get("BROWSERSTACK_ACCESS_KEY", "").strip()
        or os.environ.get("BS_KEY", "").strip()
    )
    if not user or not key:
        raise RuntimeError(
            "BrowserStack credentials missing. Export BROWSERSTACK_USERNAME and "
            "BROWSERSTACK_ACCESS_KEY (or BS_USER and BS_KEY) in the environment."
        )
    return user, key


def sanitize_text(text: str, user: str = "", key: str = "") -> str:
    """Redact credentials, basic-auth headers, and presigned URL tokens."""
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
        r"((?:auth_token|token|Signature|X-Amz-Signature|X-Amz-Credential|"
        r"AWSAccessKeyId|Expires|X-Amz-Security-Token)=)[^&\s\"'<>]+",
        r"\1[REDACTED]",
        out,
        flags=re.IGNORECASE,
    )
    return out


def slugify(name: str) -> str:
    return re.sub(r"[^a-z0-9]+", "_", name.lower()).strip("_")


def sha256_file(path: pathlib.Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as fh:
        for chunk in iter(lambda: fh.read(1024 * 1024), b""):
            h.update(chunk)
    return h.hexdigest()


# ---------------------------------------------------------------------------
# Device Catalog Parsing & Dynamic Availability Resolver
# ---------------------------------------------------------------------------


@dataclass(frozen=True)
class AvailableDevice:
    device_key: str
    device: str
    os_version: str
    os_major: int
    is_beta: bool
    platform: str
    brand: str
    form_factor: str


def normalize_device_key(value: str) -> str:
    return re.sub(r"\s+", " ", value.strip().lower())


def parse_os_major_and_beta(raw_version: str) -> Tuple[int, bool]:
    s = str(raw_version or "").strip()
    m = OS_VERSION_RE.match(s)
    if not m:
        return 0, ("beta" in s.lower() or "preview" in s.lower())
    major = int(m.group(1))
    tail = (m.group(4) or "").lower()
    is_beta = any(tok in tail for tok in ("beta", "preview", "rc", "alpha", "dev"))
    return major, is_beta


def split_device_string(device_key: str) -> Tuple[str, str]:
    raw = device_key.strip()
    m = DEVICE_OS_SUFFIX_RE.match(raw)
    if m:
        return m.group(1).strip(), m.group(2).strip()
    return raw, ""


def classify_brand(device_name: str, platform: str = "") -> str:
    cleaned = device_name.strip()
    for brand, pattern in BRAND_RULES:
        if pattern.search(cleaned):
            return brand
    if platform.lower() == "ios":
        return "Apple"
    tokens = cleaned.split()
    return tokens[0] if tokens else "Unknown"


def classify_form_factor(device_name: str) -> str:
    cleaned = device_name.strip()
    for pat in FOLDABLE_PATTERNS:
        if pat.search(cleaned):
            return "foldable"
    for pat in TABLET_PATTERNS:
        if pat.search(cleaned):
            return "tablet"
    return "phone"


def parse_available_devices_payload(
    payload: Any,
    platform: str,
) -> List[AvailableDevice]:
    """Parse BrowserStack `/espresso/v2/devices`, `/xcuitest/v2/devices`, or `/devices.json`."""
    plat = platform.strip().lower()
    raw_items: List[Any]
    if isinstance(payload, list):
        raw_items = payload
    elif isinstance(payload, dict):
        if isinstance(payload.get("devices"), list):
            raw_items = payload["devices"]
        elif isinstance(payload.get("data"), list):
            raw_items = payload["data"]
        else:
            raw_items = []
    else:
        raw_items = []

    seen: Set[str] = set()
    out: List[AvailableDevice] = []
    for item in raw_items:
        dev_name = ""
        os_ver = ""
        item_plat = plat
        if isinstance(item, str):
            dev_name, os_ver = split_device_string(item)
            if not os_ver:
                continue
            low = dev_name.lower()
            if "iphone" in low or "ipad" in low:
                item_plat = "ios"
            else:
                item_plat = "android"
        elif isinstance(item, dict):
            if item.get("realMobile") is False:
                continue
            raw_os = str(item.get("os") or item.get("platform") or "").strip().lower()
            dev_name = str(item.get("device") or item.get("name") or "").strip()
            os_ver = str(item.get("os_version") or item.get("osVersion") or "").strip()
            if not dev_name:
                continue
            if not os_ver:
                dev_name, os_ver = split_device_string(dev_name)
            if not os_ver:
                continue
            if raw_os in ("ios", "ipados", "iphone", "ipad"):
                item_plat = "ios"
            elif raw_os == "android":
                item_plat = "android"
            elif "iphone" in dev_name.lower() or "ipad" in dev_name.lower():
                item_plat = "ios"
            else:
                item_plat = "android"
        else:
            continue

        if item_plat != plat:
            continue

        key = f"{dev_name}-{os_ver}"
        norm = normalize_device_key(key)
        if norm in seen:
            continue
        seen.add(norm)
        os_major, is_beta = parse_os_major_and_beta(os_ver)
        out.append(
            AvailableDevice(
                device_key=key,
                device=dev_name,
                os_version=os_ver,
                os_major=os_major,
                is_beta=is_beta,
                platform=plat,
                brand=classify_brand(dev_name, plat),
                form_factor=classify_form_factor(dev_name),
            )
        )

    out.sort(
        key=lambda d: (
            1 if d.is_beta else 0,
            -d.os_major,
            d.brand.lower(),
            d.device.lower(),
            d.os_version.lower(),
        )
    )
    return out


def fetch_available_devices_live(
    platform: str,
    user: str,
    key: str,
    *,
    http_get: Optional[Callable[[str, Dict[str, str], int], Tuple[int, str]]] = None,
    timeout_sec: int = 30,
) -> Tuple[List[AvailableDevice], str]:
    """Query BrowserStack framework-specific `/devices` endpoint with `/devices.json` fallback."""
    plat = platform.strip().lower()
    primary_url = ESPRESSO_DEVICES_URL if plat == "android" else XCUITEST_DEVICES_URL
    token = base64.b64encode(f"{user}:{key}".encode("utf-8")).decode("ascii")
    headers = {
        "Authorization": f"Basic {token}",
        "Accept": "application/json",
        "User-Agent": "selfware-wave7-visual-auditor/1.0",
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
    errors: List[str] = []
    for url in (primary_url, DEVICES_FALLBACK_URL):
        try:
            code, body = getter(url, headers, timeout_sec)
        except Exception as exc:
            errors.append(f"{url}: {sanitize_text(str(exc), user, key)}")
            continue
        if code == 200 and body.strip():
            try:
                parsed_json = json.loads(body)
                devices = parse_available_devices_payload(parsed_json, plat)
                if devices:
                    return devices, url
                errors.append(f"{url}: returned 0 {plat} devices")
            except ValueError as exc:
                errors.append(f"{url}: invalid JSON ({exc})")
        else:
            errors.append(f"{url}: HTTP {code}")

    raise RuntimeError(
        f"Unable to fetch BrowserStack {plat} device catalog: {'; '.join(errors)}"
    )


def resolve_target_devices(
    slots: Sequence[TargetDeviceSlot],
    available_devices: Optional[Sequence[AvailableDevice]],
    *,
    platform: str,
    allow_unverified_plan: bool = False,
) -> List[Dict[str, Any]]:
    """Dynamically resolve Wave 7 slots against live/offline BrowserStack device availability.

    Guarantees:
      - Never selects a device below `slot.min_os_major` or the platform OS floor.
      - Never selects the same physical device string for two distinct slots.
      - For foldable slots, prioritizes ANY available eligible foldable before falling back
        to flagship phones (and records an honest `catalog_gap_note` if 0 foldables exist).
      - When `available_devices is None` and `allow_unverified_plan=True`, emits an honest
        `planned_unverified_catalog` entry instead of falsely claiming availability.
    """
    plat = platform.strip().lower()
    os_floor = MIN_IOS_OS_MAJOR if plat == "ios" else MIN_ANDROID_OS_MAJOR

    if available_devices is None:
        if not allow_unverified_plan:
            raise RuntimeError(
                f"Cannot resolve {plat} devices for live execution without a device catalog."
            )
        planned: List[Dict[str, Any]] = []
        for slot in slots:
            dev_name, os_ver = split_device_string(slot.preferred)
            planned.append(
                {
                    "slot_id": slot.slot_id,
                    "platform": plat,
                    "role": slot.role,
                    "target_form_factor": slot.form_factor,
                    "requested_device": slot.preferred,
                    "resolved_device": slot.preferred,
                    "resolved_brand": classify_brand(dev_name, plat),
                    "resolved_form_factor": classify_form_factor(dev_name),
                    "resolved_os_version": os_ver,
                    "resolution_status": "planned_unverified_catalog",
                    "exact_match": False,
                    "catalog_gap_note": (
                        "Dry-run without live or local catalog JSON; availability will be "
                        "resolved dynamically at execution time."
                    ),
                }
            )
        return planned

    by_norm: Dict[str, AvailableDevice] = {
        normalize_device_key(d.device_key): d for d in available_devices
    }
    claimed: Set[str] = set()
    resolved_rows: List[Dict[str, Any]] = []

    def _is_eligible(dev: AvailableDevice, slot: TargetDeviceSlot) -> bool:
        floor = max(os_floor, slot.min_os_major)
        return (
            dev.platform == plat
            and dev.os_major >= floor
            and not dev.is_beta
            and normalize_device_key(dev.device_key) not in claimed
        )

    for slot in slots:
        chosen: Optional[AvailableDevice] = None
        status = "unresolved"
        gap_note: Optional[str] = None

        # 1. Exact match on preferred device (if OS-eligible and unclaimed)
        pref_match = by_norm.get(normalize_device_key(slot.preferred))
        if pref_match is not None and _is_eligible(pref_match, slot):
            chosen = pref_match
            status = "exact_match"

        # 2. If foldable slot had no exact match, pick ANY available eligible foldable first!
        if chosen is None and slot.form_factor == "foldable":
            foldables = [
                d
                for d in available_devices
                if d.form_factor == "foldable" and _is_eligible(d, slot)
            ]
            if foldables:
                chosen = foldables[0]
                status = "dynamic_foldable_match"
                gap_note = (
                    f"Preferred foldable '{slot.preferred}' absent; resolved to live "
                    f"foldable '{chosen.device_key}'."
                )

        # 3. Ordered explicit fallback list
        if chosen is None:
            for fb in slot.fallbacks:
                fb_match = by_norm.get(normalize_device_key(fb))
                if fb_match is not None and _is_eligible(fb_match, slot):
                    chosen = fb_match
                    status = "fallback_match"
                    if slot.form_factor == "foldable" and chosen.form_factor != "foldable":
                        gap_note = (
                            f"0 eligible physical foldables in queried BrowserStack {plat} "
                            f"catalog; fell back from '{slot.preferred}' to '{chosen.device_key}'."
                        )
                    else:
                        gap_note = (
                            f"Preferred '{slot.preferred}' unavailable (or below OS floor); "
                            f"resolved to '{chosen.device_key}'."
                        )
                    break

        # 4. Intelligent catalog match by form_factor + brand_hints
        if chosen is None:
            hint_set = {b.lower() for b in slot.brand_hints}
            candidates = [
                d
                for d in available_devices
                if d.form_factor == slot.form_factor and _is_eligible(d, slot)
            ]
            hinted = [d for d in candidates if d.brand.lower() in hint_set]
            pool = hinted or candidates
            if not pool:
                pool = [d for d in available_devices if _is_eligible(d, slot)]
            if pool:
                chosen = pool[0]
                status = "catalog_auto_fallback"
                gap_note = (
                    f"Neither '{slot.preferred}' nor explicit fallbacks were available; "
                    f"auto-selected eligible catalog device '{chosen.device_key}'."
                )

        if chosen is not None:
            claimed.add(normalize_device_key(chosen.device_key))
            resolved_rows.append(
                {
                    "slot_id": slot.slot_id,
                    "platform": plat,
                    "role": slot.role,
                    "target_form_factor": slot.form_factor,
                    "requested_device": slot.preferred,
                    "resolved_device": chosen.device_key,
                    "resolved_brand": chosen.brand,
                    "resolved_form_factor": chosen.form_factor,
                    "resolved_os_version": chosen.os_version,
                    "resolution_status": status,
                    "exact_match": status == "exact_match",
                    "catalog_gap_note": gap_note,
                }
            )
        else:
            resolved_rows.append(
                {
                    "slot_id": slot.slot_id,
                    "platform": plat,
                    "role": slot.role,
                    "target_form_factor": slot.form_factor,
                    "requested_device": slot.preferred,
                    "resolved_device": None,
                    "resolved_brand": None,
                    "resolved_form_factor": None,
                    "resolved_os_version": None,
                    "resolution_status": "unresolved",
                    "exact_match": False,
                    "catalog_gap_note": (
                        f"No eligible {plat} device >= OS {max(os_floor, slot.min_os_major)} "
                        f"available in catalog for slot '{slot.slot_id}'."
                    ),
                }
            )

    return resolved_rows


# ---------------------------------------------------------------------------
# Pure-Python Stdlib PNG Decoder & Encoder (Zero Pillow / PIL Required!)
# ---------------------------------------------------------------------------


PNG_SIGNATURE = b"\x89PNG\r\n\x1a\n"

# Adam7 interlace pass geometry: (x0, y0, dx, dy)
_ADAM7_PASSES: Tuple[Tuple[int, int, int, int], ...] = (
    (0, 0, 8, 8),
    (4, 0, 8, 8),
    (0, 4, 4, 8),
    (2, 0, 4, 4),
    (0, 2, 2, 4),
    (1, 0, 2, 2),
    (0, 1, 1, 2),
)


class PngDecodeError(ValueError):
    """Raised when a PNG file is corrupt, truncated, or unsupported."""


@dataclass
class DecodedPng:
    width: int
    height: int
    bit_depth: int
    color_type: int
    rgb_bytes: bytes  # flat RGB buffer of length width * height * 3

    def pixel_rgb(self, x: int, y: int) -> Tuple[int, int, int]:
        idx = (y * self.width + x) * 3
        b = self.rgb_bytes
        return b[idx], b[idx + 1], b[idx + 2]


def _paeth_predictor(a: int, b: int, c: int) -> int:
    p = a + b - c
    pa = p - a if p >= a else a - p
    pb = p - b if p >= b else b - p
    pc = p - c if p >= c else c - p
    if pa <= pb and pa <= pc:
        return a
    if pb <= pc:
        return b
    return c


def _unfilter_scanlines(
    raw: bytes,
    offset: int,
    width: int,
    height: int,
    bpp: int,
    stride: int,
) -> Tuple[List[bytes], int]:
    """Reconstruct PNG scanlines for a single image or Adam7 pass."""
    rows: List[bytes] = []
    prev = bytearray(stride)
    pos = offset
    total_len = len(raw)

    for _ in range(height):
        if pos + 1 + stride > total_len:
            raise PngDecodeError("Truncated PNG image data stream")
        ftype = raw[pos]
        pos += 1
        cur = bytearray(raw[pos : pos + stride])
        pos += stride

        if ftype == 0:
            pass
        elif ftype == 1:  # Sub
            for i in range(bpp, stride):
                cur[i] = (cur[i] + cur[i - bpp]) & 0xFF
        elif ftype == 2:  # Up
            for i in range(stride):
                cur[i] = (cur[i] + prev[i]) & 0xFF
        elif ftype == 3:  # Average
            for i in range(bpp):
                cur[i] = (cur[i] + (prev[i] >> 1)) & 0xFF
            for i in range(bpp, stride):
                cur[i] = (cur[i] + ((cur[i - bpp] + prev[i]) >> 1)) & 0xFF
        elif ftype == 4:  # Paeth (inlined with fast paths for flat UI regions)
            for i in range(bpp):
                cur[i] = (cur[i] + prev[i]) & 0xFF
            for i in range(bpp, stride):
                a = cur[i - bpp]
                b = prev[i]
                c = prev[i - bpp]
                if b == c:
                    pr = a
                elif a == c:
                    pr = b
                else:
                    pa = b - c
                    if pa < 0:
                        pa = -pa
                    pb = a - c
                    if pb < 0:
                        pb = -pb
                    pc = a + b - c - c
                    if pc < 0:
                        pc = -pc
                    if pa <= pb and pa <= pc:
                        pr = a
                    elif pb <= pc:
                        pr = b
                    else:
                        pr = c
                cur[i] = (cur[i] + pr) & 0xFF
        else:
            raise PngDecodeError(f"Unknown PNG scanline filter type: {ftype}")

        rows.append(bytes(cur))
        prev = cur

    return rows, pos


def _scanline_to_rgb_row(
    row: bytes,
    width: int,
    bit_depth: int,
    color_type: int,
    palette: Optional[bytes],
) -> bytes:
    """Convert a single unfiltered PNG scanline into flat 8-bit RGB bytes (width * 3)."""
    if color_type == 2 and bit_depth == 8:
        return row[: width * 3]

    out = bytearray(width * 3)
    if color_type == 6 and bit_depth == 8:
        # RGBA -> RGB (slice-copy every 4 bytes; fast path for opaque screenshots)
        out[0::3] = row[0 : width * 4 : 4]
        out[1::3] = row[1 : width * 4 : 4]
        out[2::3] = row[2 : width * 4 : 4]
        return bytes(out)

    if color_type == 0:
        if bit_depth == 8:
            out[0::3] = row[:width]
            out[1::3] = row[:width]
            out[2::3] = row[:width]
            return bytes(out)
        if bit_depth == 16:
            hi = row[0 : width * 2 : 2]
            out[0::3] = hi
            out[1::3] = hi
            out[2::3] = hi
            return bytes(out)
        # Sub-byte grayscale (1, 2, 4 bit)
        max_val = (1 << bit_depth) - 1
        mask = max_val
        per_byte = 8 // bit_depth
        for x in range(width):
            byte_val = row[x // per_byte]
            shift = 8 - bit_depth * ((x % per_byte) + 1)
            sample = (byte_val >> shift) & mask
            v = (sample * 255) // max_val
            o = x * 3
            out[o] = v
            out[o + 1] = v
            out[o + 2] = v
        return bytes(out)

    if color_type == 4:
        if bit_depth == 8:
            g = row[0 : width * 2 : 2]
            out[0::3] = g
            out[1::3] = g
            out[2::3] = g
            return bytes(out)
        if bit_depth == 16:
            g = row[0 : width * 4 : 4]
            out[0::3] = g
            out[1::3] = g
            out[2::3] = g
            return bytes(out)

    if color_type == 2 and bit_depth == 16:
        out[0::3] = row[0 : width * 6 : 6]
        out[1::3] = row[2 : width * 6 : 6]
        out[2::3] = row[4 : width * 6 : 6]
        return bytes(out)

    if color_type == 6 and bit_depth == 16:
        out[0::3] = row[0 : width * 8 : 8]
        out[1::3] = row[2 : width * 8 : 8]
        out[2::3] = row[4 : width * 8 : 8]
        return bytes(out)

    if color_type == 3:
        if palette is None:
            raise PngDecodeError("Indexed PNG missing PLTE palette chunk")
        pal_len = len(palette) // 3
        if bit_depth == 8:
            for x in range(width):
                idx = row[x]
                if idx >= pal_len:
                    raise PngDecodeError(f"Palette index {idx} out of range ({pal_len})")
                p = idx * 3
                o = x * 3
                out[o : o + 3] = palette[p : p + 3]
            return bytes(out)
        mask = (1 << bit_depth) - 1
        per_byte = 8 // bit_depth
        for x in range(width):
            byte_val = row[x // per_byte]
            shift = 8 - bit_depth * ((x % per_byte) + 1)
            idx = (byte_val >> shift) & mask
            if idx >= pal_len:
                raise PngDecodeError(f"Palette index {idx} out of range ({pal_len})")
            p = idx * 3
            o = x * 3
            out[o : o + 3] = palette[p : p + 3]
        return bytes(out)

    raise PngDecodeError(
        f"Unsupported PNG color_type={color_type}, bit_depth={bit_depth}"
    )


def decode_png_bytes(data: bytes) -> DecodedPng:
    """Decode raw PNG bytes into flat 8-bit RGB bytes using pure Python stdlib."""
    if len(data) < 33 or data[:8] != PNG_SIGNATURE:
        raise PngDecodeError("Invalid PNG signature or file too small")

    pos = 8
    width = height = bit_depth = color_type = compression = filter_method = interlace = 0
    seen_ihdr = False
    palette: Optional[bytes] = None
    idat_chunks: List[bytes] = []

    while pos + 12 <= len(data):
        chunk_len, chunk_type = struct.unpack(">I4s", data[pos : pos + 8])
        pos += 8
        if pos + chunk_len + 4 > len(data):
            raise PngDecodeError(f"Truncated PNG chunk {chunk_type!r}")
        chunk_data = data[pos : pos + chunk_len]
        pos += chunk_len
        (expected_crc,) = struct.unpack(">I", data[pos : pos + 4])
        pos += 4

        actual_crc = zlib.crc32(chunk_type)
        actual_crc = zlib.crc32(chunk_data, actual_crc) & 0xFFFFFFFF
        if actual_crc != expected_crc:
            raise PngDecodeError(
                f"CRC mismatch in PNG chunk {chunk_type!r}: "
                f"expected 0x{expected_crc:08x}, got 0x{actual_crc:08x}"
            )

        if chunk_type == b"IHDR":
            if chunk_len != 13:
                raise PngDecodeError(f"Invalid IHDR length: {chunk_len}")
            (
                width,
                height,
                bit_depth,
                color_type,
                compression,
                filter_method,
                interlace,
            ) = struct.unpack(">IIBBBBB", chunk_data)
            seen_ihdr = True
        elif chunk_type == b"PLTE":
            if chunk_len % 3 != 0:
                raise PngDecodeError(f"Invalid PLTE length: {chunk_len}")
            palette = chunk_data
        elif chunk_type == b"IDAT":
            idat_chunks.append(chunk_data)
        elif chunk_type == b"IEND":
            break

    if not seen_ihdr or width <= 0 or height <= 0:
        raise PngDecodeError("Missing or invalid PNG IHDR chunk")
    if width > 8192 or height > 8192 or (width * height) > 33_554_432:
        raise PngDecodeError(
            f"PNG dimensions {width}x{height} exceed safe decompression bound (max 8192px / 32MP)"
        )
    if compression != 0 or filter_method != 0:
        raise PngDecodeError(
            f"Unsupported PNG compression={compression}/filter={filter_method}"
        )
    if interlace not in (0, 1):
        raise PngDecodeError(f"Unsupported PNG interlace method: {interlace}")
    if color_type not in (0, 2, 3, 4, 6):
        raise PngDecodeError(f"Unsupported PNG color type: {color_type}")
    if bit_depth not in (1, 2, 4, 8, 16):
        raise PngDecodeError(f"Unsupported PNG bit depth: {bit_depth}")
    if not idat_chunks:
        raise PngDecodeError("PNG contains no IDAT chunks")

    samples_per_pixel = {0: 1, 2: 3, 3: 1, 4: 2, 6: 4}[color_type]
    bits_per_pixel = samples_per_pixel * bit_depth
    bpp = max(1, (bits_per_pixel + 7) // 8)
    max_decomp_bytes = (height * ((width * bits_per_pixel + 7) // 8 + 1)) * 2 + 4096

    try:
        decomp = zlib.decompressobj()
        raw = decomp.decompress(b"".join(idat_chunks), max_decomp_bytes)
        if decomp.unconsumed_tail:
            raise PngDecodeError(
                f"Decompressed PNG stream exceeded safe bound ({max_decomp_bytes} bytes)"
            )
        raw += decomp.flush()
    except zlib.error as exc:
        raise PngDecodeError(f"zlib decompression failed: {exc}") from None

    if interlace == 0:
        stride = (width * bits_per_pixel + 7) // 8
        rows, _ = _unfilter_scanlines(raw, 0, width, height, bpp, stride)
        rgb_chunks = [
            _scanline_to_rgb_row(r, width, bit_depth, color_type, palette) for r in rows
        ]
        rgb_bytes = b"".join(rgb_chunks)
    else:
        # Adam7 interlaced decoding
        canvas = bytearray(width * height * 3)
        offset = 0
        for x0, y0, dx, dy in _ADAM7_PASSES:
            pass_w = (width - x0 + dx - 1) // dx if width > x0 else 0
            pass_h = (height - y0 + dy - 1) // dy if height > y0 else 0
            if pass_w <= 0 or pass_h <= 0:
                continue
            pass_stride = (pass_w * bits_per_pixel + 7) // 8
            pass_rows, offset = _unfilter_scanlines(
                raw, offset, pass_w, pass_h, bpp, pass_stride
            )
            for py, prow in enumerate(pass_rows):
                rgb_row = _scanline_to_rgb_row(
                    prow, pass_w, bit_depth, color_type, palette
                )
                dst_y = y0 + py * dy
                row_base = dst_y * width * 3
                for px in range(pass_w):
                    dst_x = x0 + px * dx
                    dst_idx = row_base + dst_x * 3
                    src_idx = px * 3
                    canvas[dst_idx : dst_idx + 3] = rgb_row[src_idx : src_idx + 3]
        rgb_bytes = bytes(canvas)

    return DecodedPng(
        width=width,
        height=height,
        bit_depth=bit_depth,
        color_type=color_type,
        rgb_bytes=rgb_bytes,
    )


def decode_png_file(path: pathlib.Path) -> DecodedPng:
    return decode_png_bytes(path.read_bytes())


def _make_png_chunk(chunk_type: bytes, data: bytes) -> bytes:
    crc = zlib.crc32(chunk_type)
    crc = zlib.crc32(data, crc) & 0xFFFFFFFF
    return struct.pack(">I", len(data)) + chunk_type + data + struct.pack(">I", crc)


def encode_png_rgb(
    width: int,
    height: int,
    rgb_bytes: bytes,
    *,
    filter_type: int = 0,
    color_type: int = 2,
) -> bytes:
    """Pure-Python PNG encoder (supports RGB color_type=2 or RGBA color_type=6)."""
    if color_type == 2:
        if len(rgb_bytes) != width * height * 3:
            raise ValueError("rgb_bytes length must equal width * height * 3")
        bpp = 3
        row_len = width * 3
        raw_rows = [rgb_bytes[y * row_len : (y + 1) * row_len] for y in range(height)]
    elif color_type == 6:
        if len(rgb_bytes) != width * height * 4:
            raise ValueError("rgba bytes length must equal width * height * 4")
        bpp = 4
        row_len = width * 4
        raw_rows = [rgb_bytes[y * row_len : (y + 1) * row_len] for y in range(height)]
    else:
        raise ValueError(f"Unsupported encode color_type={color_type}")

    scanlines = bytearray()
    prev = bytes(row_len)
    for row in raw_rows:
        scanlines.append(filter_type)
        if filter_type == 0:
            scanlines.extend(row)
        elif filter_type == 1:
            filt = bytearray(row_len)
            for i in range(row_len):
                left = row[i - bpp] if i >= bpp else 0
                filt[i] = (row[i] - left) & 0xFF
            scanlines.extend(filt)
        elif filter_type == 2:
            filt = bytearray((row[i] - prev[i]) & 0xFF for i in range(row_len))
            scanlines.extend(filt)
        elif filter_type == 3:
            filt = bytearray(row_len)
            for i in range(row_len):
                a = row[i - bpp] if i >= bpp else 0
                b = prev[i]
                filt[i] = (row[i] - ((a + b) >> 1)) & 0xFF
            scanlines.extend(filt)
        elif filter_type == 4:
            filt = bytearray(row_len)
            for i in range(row_len):
                a = row[i - bpp] if i >= bpp else 0
                b = prev[i]
                c = prev[i - bpp] if i >= bpp else 0
                filt[i] = (row[i] - _paeth_predictor(a, b, c)) & 0xFF
            scanlines.extend(filt)
        else:
            raise ValueError(f"Unsupported encode filter_type={filter_type}")
        prev = row

    ihdr = struct.pack(">IIBBBBB", width, height, 8, color_type, 0, 0, 0)
    compressed = zlib.compress(bytes(scanlines), level=6)
    return (
        PNG_SIGNATURE
        + _make_png_chunk(b"IHDR", ihdr)
        + _make_png_chunk(b"IDAT", compressed)
        + _make_png_chunk(b"IEND", b"")
    )


# ---------------------------------------------------------------------------
# Visual Quality Metrics & Automated Defect Detection
# ---------------------------------------------------------------------------

# Precomputed sRGB byte [0..255] -> WCAG 2.1 linear component lookup table.
_SRGB_TO_LINEAR_LUT: Tuple[float, ...] = tuple(
    (c / 255.0) / 12.92
    if (c / 255.0) <= 0.04045
    else (((c / 255.0) + 0.055) / 1.055) ** 2.4
    for c in range(256)
)


def _srgb_luma(r: int, g: int, b: int) -> float:
    return (0.2126 * r + 0.7152 * g + 0.0722 * b) / 255.0


def _wcag_relative_luminance(r: int, g: int, b: int) -> float:
    return (
        0.2126 * _SRGB_TO_LINEAR_LUT[r]
        + 0.7152 * _SRGB_TO_LINEAR_LUT[g]
        + 0.0722 * _SRGB_TO_LINEAR_LUT[b]
    )


def classify_screenshot_style_polarity(filename: str) -> Optional[str]:
    """Infer expected style polarity (`dark` | `light` | None) from screenshot filename."""
    low = filename.lower()
    for tok in DARK_STYLE_TOKENS:
        if tok in low:
            return "dark"
    for tok in LIGHT_STYLE_TOKENS:
        if tok in low:
            return "light"
    return None


def classify_screenshot_studio(filename: str) -> Optional[str]:
    """Infer Sovereign Studio ID from screenshot filename."""
    low = filename.lower()
    for studio_id, tokens in STUDIO_TOKENS:
        if any(tok in low for tok in tokens):
            return studio_id
    return None


def compute_thumbnail_fingerprint(img: DecodedPng, grid_w: int = 16, grid_h: int = 16) -> List[float]:
    """Compute a deterministic 16x16 luma grid fingerprint for studio differentiation checks."""
    fp: List[float] = []
    w = img.width
    h = img.height
    buf = img.rgb_bytes
    for gy in range(grid_h):
        y = min(h - 1, int(((gy + 0.5) / grid_h) * h))
        row_off = y * w * 3
        for gx in range(grid_w):
            x = min(w - 1, int(((gx + 0.5) / grid_w) * w))
            idx = row_off + x * 3
            fp.append(_srgb_luma(buf[idx], buf[idx + 1], buf[idx + 2]))
    return fp


def fingerprint_mean_abs_diff(fp_a: Sequence[float], fp_b: Sequence[float]) -> float:
    if not fp_a or len(fp_a) != len(fp_b):
        return 0.0
    return sum(abs(a - b) for a, b in zip(fp_a, fp_b)) / float(len(fp_a))


def _crop_video_pillarbox(img: DecodedPng) -> DecodedPng:
    """Remove symmetric pure-black (`<= 4`) pillarbox/letterbox padding added by video containers.

    BrowserStack records portrait phone sessions inside square (`800x800`) MP4 frames with
    ~25-30% pure `#000000` black bars on left and right. Cropping ONLY symmetric pure-black
    borders (`>= 99%` near-black across the entire edge, width >= 8% on BOTH sides) preserves
    every real un-pillarboxed screenshot 100% untouched while preventing black borders from
    biasing luminance or status-bar contrast checks.
    """
    w, h = img.width, img.height
    buf = img.rgb_bytes
    if w < 64 or h < 64:
        return img

    sample_y_step = max(1, h // 64)
    sample_ys = list(range(0, h, sample_y_step))

    def _col_is_black(x: int) -> bool:
        dark = 0
        for y in sample_ys:
            idx = (y * w + x) * 3
            if buf[idx] <= 6 and buf[idx + 1] <= 6 and buf[idx + 2] <= 6:
                dark += 1
        return dark >= int(len(sample_ys) * 0.99)

    left = 0
    while left < w // 2 and _col_is_black(left):
        left += 1
    right = w - 1
    while right > left and _col_is_black(right):
        right -= 1

    min_bar = max(8, int(w * 0.06))
    new_w = right - left + 1
    if left >= min_bar and (w - 1 - right) >= min_bar and new_w >= max(32, w // 4):
        out = bytearray(new_w * h * 3)
        row_bytes = new_w * 3
        for y in range(h):
            src_off = (y * w + left) * 3
            dst_off = y * row_bytes
            out[dst_off : dst_off + row_bytes] = buf[src_off : src_off + row_bytes]
        return DecodedPng(
            width=new_w,
            height=h,
            bit_depth=img.bit_depth,
            color_type=img.color_type,
            rgb_bytes=bytes(out),
        )
    return img


def _fast_luma_mean_std(img: DecodedPng) -> Tuple[float, float]:
    """Fast 32x32 grid (mean, std) sRGB luminance over the active (pillarbox-cropped) viewport."""
    cropped = _crop_video_pillarbox(img)
    w, h = cropped.width, cropped.height
    buf = cropped.rgb_bytes
    ys = [min(h - 1, int(((gy + 0.5) / 32.0) * h)) for gy in range(32)]
    xs = [min(w - 1, int(((gx + 0.5) / 32.0) * w)) for gx in range(32)]
    total = 0.0
    total2 = 0.0
    count = 0
    for y in ys:
        row_off = y * w * 3
        for x in xs:
            idx = row_off + x * 3
            yv = _srgb_luma(buf[idx], buf[idx + 1], buf[idx + 2])
            total += yv
            total2 += yv * yv
            count += 1
    mean_y = total / max(1, count)
    var_y = max(0.0, (total2 / max(1, count)) - mean_y * mean_y)
    return mean_y, math.sqrt(var_y)


def _fast_mean_luma(img: DecodedPng) -> float:
    return _fast_luma_mean_std(img)[0]


def audit_png_screenshot(
    path: pathlib.Path,
    *,
    min_status_bar_contrast: float = 3.0,
    min_luminance_std: float = 0.015,
    max_dominant_bucket_fraction: float = 0.992,
) -> Dict[str, Any]:
    """Decode and audit a single PNG screenshot for blank crashes and status-bar contrast."""
    filename = path.name
    expected_polarity = classify_screenshot_style_polarity(filename)
    studio_id = classify_screenshot_studio(filename)
    defects: List[Dict[str, Any]] = []

    try:
        img = _crop_video_pillarbox(decode_png_file(path))
    except Exception as exc:
        defects.append(
            {
                "violation_kind": "corrupt_or_unreadable_png",
                "severity": "critical",
                "detail": f"PNG decode failed for {filename}: {exc}",
            }
        )
        return {
            "filename": filename,
            "path": str(path),
            "decoded": False,
            "expected_polarity": expected_polarity,
            "studio_id": studio_id,
            "passed": False,
            "defects": defects,
        }

    w, h = img.width, img.height
    buf = img.rgb_bytes

    # 1. Body pixel sampling (deterministic stride targeting <= ~40k samples)
    step = max(1, int(math.sqrt((w * h) / 40000.0)))
    n_samples = 0
    sum_y = 0.0
    sum_y2 = 0.0
    sum_lin = 0.0
    sum_r = sum_g = sum_b = 0.0
    sum_r2 = sum_g2 = sum_b2 = 0.0
    buckets: Dict[int, int] = {}
    edge_pairs = 0
    edge_active = 0

    for y in range(0, h, step):
        row_off = y * w * 3
        prev_y_val: Optional[float] = None
        for x in range(0, w, step):
            idx = row_off + x * 3
            r = buf[idx]
            g = buf[idx + 1]
            b = buf[idx + 2]
            yv = _srgb_luma(r, g, b)
            lv = _wcag_relative_luminance(r, g, b)

            n_samples += 1
            sum_y += yv
            sum_y2 += yv * yv
            sum_lin += lv

            rf, gf, bf = r / 255.0, g / 255.0, b / 255.0
            sum_r += rf
            sum_g += gf
            sum_b += bf
            sum_r2 += rf * rf
            sum_g2 += gf * gf
            sum_b2 += bf * bf

            bucket = ((r >> 4) << 8) | ((g >> 4) << 4) | (b >> 4)
            buckets[bucket] = buckets.get(bucket, 0) + 1

            if prev_y_val is not None:
                edge_pairs += 1
                if abs(yv - prev_y_val) > (12.0 / 255.0):
                    edge_active += 1
            prev_y_val = yv

    mean_y = sum_y / max(1, n_samples)
    var_y = max(0.0, (sum_y2 / max(1, n_samples)) - mean_y * mean_y)
    std_y = math.sqrt(var_y)
    mean_lin = sum_lin / max(1, n_samples)

    std_r = math.sqrt(max(0.0, (sum_r2 / max(1, n_samples)) - (sum_r / max(1, n_samples)) ** 2))
    std_g = math.sqrt(max(0.0, (sum_g2 / max(1, n_samples)) - (sum_g / max(1, n_samples)) ** 2))
    std_b = math.sqrt(max(0.0, (sum_b2 / max(1, n_samples)) - (sum_b / max(1, n_samples)) ** 2))
    max_channel_std = max(std_r, std_g, std_b)

    dominant_bucket_fraction = max(buckets.values()) / float(max(1, n_samples))
    edge_activity_ratio = edge_active / float(max(1, edge_pairs))

    is_blank = (std_y < min_luminance_std and max_channel_std < min_luminance_std) or (
        dominant_bucket_fraction >= max_dominant_bucket_fraction
        and edge_activity_ratio < 0.002
    )
    if is_blank:
        defects.append(
            {
                "violation_kind": "blank_or_solid_screen",
                "severity": "critical",
                "detail": (
                    f"Screen appears blank/solid crash frame: mean_lum={mean_y:.4f}, "
                    f"std_lum={std_y:.4f}, max_rgb_std={max_channel_std:.4f}, "
                    f"dominant_fraction={dominant_bucket_fraction:.4f}, "
                    f"edge_activity={edge_activity_ratio:.4f}"
                ),
            }
        )

    # 2. Status-bar top-band WCAG contrast audit (top ~5% of viewport)
    top_band_h = max(4, min(h // 4, int(round(h * 0.05))))
    top_x_step = max(1, w // 360)
    top_lin_lums: List[float] = []
    top_srgb_lums: List[float] = []

    for y in range(top_band_h):
        row_off = y * w * 3
        for x in range(0, w, top_x_step):
            idx = row_off + x * 3
            r = buf[idx]
            g = buf[idx + 1]
            b = buf[idx + 2]
            top_lin_lums.append(_wcag_relative_luminance(r, g, b))
            top_srgb_lums.append(_srgb_luma(r, g, b))

    top_lin_lums.sort()
    top_srgb_lums.sort()
    tn = len(top_lin_lums)
    top_bg_lin = top_lin_lums[tn // 2]
    top_bg_srgb = top_srgb_lums[tn // 2]

    # Use 0.5th percentile for light background (dark icons) and 99.5th for dark background (light icons).
    if top_bg_srgb >= 0.5:
        fg_idx = max(0, min(tn - 1, int(tn * 0.005)))
        top_fg_lin = top_lin_lums[fg_idx]
        top_fg_srgb = top_srgb_lums[fg_idx]
        top_band_polarity = "light_bg"
    else:
        fg_idx = max(0, min(tn - 1, int(tn * 0.995)))
        top_fg_lin = top_lin_lums[fg_idx]
        top_fg_srgb = top_srgb_lums[fg_idx]
        top_band_polarity = "dark_bg"

    top_contrast = (max(top_bg_lin, top_fg_lin) + 0.05) / (
        min(top_bg_lin, top_fg_lin) + 0.05
    )

    status_bar_ok = True
    if not is_blank and top_contrast < min_status_bar_contrast:
        status_bar_ok = False
        if top_bg_srgb >= 0.60:
            v_kind = "status_bar_light_mode_contrast_defect"
            detail = (
                f"Light-mode status-bar white-on-white / low-contrast regression: "
                f"top_bg_lum={top_bg_srgb:.3f}, top_fg_lum={top_fg_srgb:.3f}, "
                f"wcag_contrast={top_contrast:.2f}:1 < {min_status_bar_contrast:.1f}:1"
            )
        else:
            v_kind = "status_bar_dark_mode_contrast_defect"
            detail = (
                f"Dark-mode status-bar low-contrast regression: "
                f"top_bg_lum={top_bg_srgb:.3f}, top_fg_lum={top_fg_srgb:.3f}, "
                f"wcag_contrast={top_contrast:.2f}:1 < {min_status_bar_contrast:.1f}:1"
            )
        defects.append(
            {
                "violation_kind": v_kind,
                "severity": "high",
                "detail": detail,
            }
        )

    # 3. Expected polarity consistency sanity check
    inferred_polarity = "light" if mean_y >= 0.5 else "dark"
    if not is_blank and expected_polarity == "light" and mean_y < 0.45:
        defects.append(
            {
                "violation_kind": "expected_light_palette_rendered_dark",
                "severity": "high",
                "detail": (
                    f"Filename '{filename}' expects Light palette but measured "
                    f"mean_luminance={mean_y:.3f} (< 0.45)."
                ),
            }
        )
    elif not is_blank and expected_polarity == "dark" and mean_y > 0.55:
        defects.append(
            {
                "violation_kind": "expected_dark_palette_rendered_light",
                "severity": "high",
                "detail": (
                    f"Filename '{filename}' expects Dark palette but measured "
                    f"mean_luminance={mean_y:.3f} (> 0.55)."
                ),
            }
        )

    fingerprint = compute_thumbnail_fingerprint(img)

    return {
        "filename": filename,
        "path": str(path),
        "decoded": True,
        "width": w,
        "height": h,
        "bit_depth": img.bit_depth,
        "color_type": img.color_type,
        "expected_polarity": expected_polarity,
        "inferred_polarity": inferred_polarity,
        "studio_id": studio_id,
        "mean_luminance": round(mean_y, 4),
        "mean_relative_luminance": round(mean_lin, 4),
        "std_luminance": round(std_y, 4),
        "max_rgb_channel_std": round(max_channel_std, 4),
        "dominant_color_fraction": round(dominant_bucket_fraction, 4),
        "edge_activity_ratio": round(edge_activity_ratio, 4),
        "is_blank_or_solid": is_blank,
        "top_band_height_px": top_band_h,
        "top_band_polarity": top_band_polarity,
        "top_band_bg_luminance": round(top_bg_srgb, 4),
        "top_band_fg_luminance": round(top_fg_srgb, 4),
        "top_band_contrast_ratio": round(top_contrast, 2),
        "status_bar_contrast_ok": status_bar_ok,
        "passed": len(defects) == 0,
        "defects": defects,
        "_fingerprint": fingerprint,
    }


def verify_zero_egress_from_logs(log_texts: Sequence[str]) -> Dict[str, Any]:
    """Verify strict 0 B external cloud TX egress across Android & iOS session logs."""
    observed_tx_samples: List[int] = []
    proof_lines: List[str] = []
    violations: List[str] = []
    receipts: List[Dict[str, Any]] = []

    for blob in log_texts:
        if not blob:
            continue
        for line in blob.splitlines():
            m_ts = TRAFFICSTATS_RE.search(line)
            if m_ts:
                tx_bytes = int(m_ts.group(1))
                observed_tx_samples.append(tx_bytes)
                proof_lines.append(line.strip())
                if tx_bytes > 0:
                    violations.append(
                        f"Non-zero Android TrafficStats UID TX delta={tx_bytes} B: {line.strip()[:160]}"
                    )

            for rec_re in (WAVE7_RECEIPT_RE, IOS_RECEIPT_RE):
                m_rec = rec_re.search(line)
                if m_rec:
                    try:
                        obj = json.loads(m_rec.group(1))
                    except ValueError:
                        continue
                    if isinstance(obj, dict):
                        receipts.append(obj)
                        if "cloud_egress_bytes" in obj:
                            val = int(obj["cloud_egress_bytes"])
                            observed_tx_samples.append(val)
                            proof_lines.append(
                                f"receipt[{obj.get('suite', 'wave7')}] cloud_egress_bytes={val}"
                            )
                            if val > 0:
                                violations.append(
                                    f"Non-zero cloud_egress_bytes={val} in receipt '{obj.get('suite')}'"
                                )

            m_kv = EGRESS_BYTES_KV_RE.search(line)
            if m_kv and not WAVE7_RECEIPT_RE.search(line) and not IOS_RECEIPT_RE.search(line):
                val = int(m_kv.group(1))
                observed_tx_samples.append(val)
                proof_lines.append(line.strip())
                if val > 0:
                    violations.append(f"Non-zero cloud_egress_bytes={val}: {line.strip()[:160]}")

    has_proof = len(observed_tx_samples) > 0
    max_tx = max(observed_tx_samples) if observed_tx_samples else None
    zero_verified = has_proof and max_tx == 0 and len(violations) == 0

    return {
        "zero_egress_verified": zero_verified,
        "has_egress_proof": has_proof,
        "samples_count": len(observed_tx_samples),
        "max_observed_tx_bytes": max_tx,
        "violations": violations,
        "proof_highlights": proof_lines[:20],
        "receipts": receipts,
    }


def audit_device_directory(
    device_key: str,
    device_dir: pathlib.Path,
    *,
    platform: str = "android",
    min_palette_delta: float = 0.25,
    min_status_bar_contrast: float = 3.0,
    min_studio_diff: float = 0.025,
    require_egress_proof: bool = True,
) -> Dict[str, Any]:
    """Audit all PNG screenshots and session logs for a single physical device."""
    png_paths = sorted(
        p for p in device_dir.rglob("*.png") if p.is_file() and not p.name.startswith(".")
    )
    screenshot_reports: List[Dict[str, Any]] = []
    device_defects: List[Dict[str, Any]] = []

    if not png_paths:
        device_defects.append(
            {
                "violation_kind": "missing_device_screenshots",
                "severity": "critical",
                "screenshot": None,
                "studio_id": "wave7_capture",
                "detail": f"No PNG screenshots found under {device_dir}",
            }
        )

    for png_path in png_paths:
        rep = audit_png_screenshot(
            png_path,
            min_status_bar_contrast=min_status_bar_contrast,
        )
        screenshot_reports.append(rep)
        for d in rep.get("defects", []):
            device_defects.append(
                {
                    "violation_kind": d["violation_kind"],
                    "severity": d["severity"],
                    "screenshot": rep["filename"],
                    "studio_id": rep.get("studio_id") or "live_ui_sculptor",
                    "detail": d["detail"],
                }
            )

    # Palette Dark vs Light differentiation check
    dark_shots = [
        r
        for r in screenshot_reports
        if r.get("decoded")
        and not r.get("is_blank_or_solid")
        and r.get("expected_polarity") == "dark"
    ]
    light_shots = [
        r
        for r in screenshot_reports
        if r.get("decoded")
        and not r.get("is_blank_or_solid")
        and r.get("expected_polarity") == "light"
    ]

    palette_diff: Dict[str, Any] = {
        "checked": False,
        "passed": False,
        "dark_frames": [r["filename"] for r in dark_shots],
        "light_frames": [r["filename"] for r in light_shots],
        "dark_mean_luminance": None,
        "light_mean_luminance": None,
        "luminance_delta": None,
        "min_required_delta": min_palette_delta,
    }
    if dark_shots and light_shots:
        dark_mean = sum(float(r["mean_luminance"]) for r in dark_shots) / len(dark_shots)
        light_mean = sum(float(r["mean_luminance"]) for r in light_shots) / len(light_shots)
        delta = light_mean - dark_mean
        palette_ok = delta >= min_palette_delta
        palette_diff.update(
            {
                "checked": True,
                "passed": palette_ok,
                "dark_mean_luminance": round(dark_mean, 4),
                "light_mean_luminance": round(light_mean, 4),
                "luminance_delta": round(delta, 4),
            }
        )
        if not palette_ok:
            device_defects.append(
                {
                    "violation_kind": "palette_luminance_delta_below_threshold",
                    "severity": "high",
                    "screenshot": f"{dark_shots[0]['filename']} vs {light_shots[0]['filename']}",
                    "studio_id": "live_ui_sculptor",
                    "detail": (
                        f"Fresh Styles Dark vs Light luminance delta={delta:.4f} < "
                        f"{min_palette_delta:.2f} (dark={dark_mean:.4f}, light={light_mean:.4f})"
                    ),
                }
            )

    # Cross-studio visual differentiation check (detect stuck/frozen studio navigation)
    by_studio: Dict[str, Dict[str, Any]] = {}
    for rep in screenshot_reports:
        sid = rep.get("studio_id")
        if sid and rep.get("decoded") and not rep.get("is_blank_or_solid") and sid not in by_studio:
            by_studio[sid] = rep

    studio_pairs_checked = 0
    duplicate_studio_pairs: List[Dict[str, Any]] = []
    studio_ids = sorted(by_studio.keys())
    for i in range(len(studio_ids)):
        for j in range(i + 1, len(studio_ids)):
            s1, s2 = studio_ids[i], studio_ids[j]
            diff = fingerprint_mean_abs_diff(
                by_studio[s1].get("_fingerprint") or [],
                by_studio[s2].get("_fingerprint") or [],
            )
            studio_pairs_checked += 1
            if diff < min_studio_diff:
                duplicate_studio_pairs.append(
                    {
                        "studio_a": s1,
                        "studio_b": s2,
                        "mean_abs_diff": round(diff, 4),
                    }
                )
                device_defects.append(
                    {
                        "violation_kind": "studio_navigation_frozen",
                        "severity": "high",
                        "screenshot": f"{by_studio[s1]['filename']} vs {by_studio[s2]['filename']}",
                        "studio_id": s2,
                        "detail": (
                            f"Distinct studios '{s1}' and '{s2}' rendered nearly identical "
                            f"frames (mean_abs_diff={diff:.4f} < {min_studio_diff:.3f})."
                        ),
                    }
                )

    studio_diversity = {
        "distinct_studios_captured": studio_ids,
        "studio_pairs_checked": studio_pairs_checked,
        "duplicate_pairs": duplicate_studio_pairs,
        "passed": len(duplicate_studio_pairs) == 0,
    }

    # Log zero-egress audit
    log_texts: List[str] = []
    for ext in ("*.log", "*.txt", "*.jsonl"):
        for lp in sorted(device_dir.rglob(ext)):
            if lp.is_file():
                try:
                    log_texts.append(lp.read_text(encoding="utf-8", errors="replace"))
                except OSError:
                    pass
    egress_audit = verify_zero_egress_from_logs(log_texts)

    if egress_audit["violations"]:
        for v in egress_audit["violations"]:
            device_defects.append(
                {
                    "violation_kind": "zero_egress_violation",
                    "severity": "critical",
                    "screenshot": None,
                    "studio_id": "airgap_network_guard",
                    "detail": v,
                }
            )
    elif require_egress_proof and not egress_audit["has_egress_proof"]:
        device_defects.append(
            {
                "violation_kind": "missing_zero_egress_proof",
                "severity": "high",
                "screenshot": None,
                "studio_id": "airgap_network_guard",
                "detail": (
                    f"No TrafficStats / WAVE7_VISUAL_RECEIPT zero-egress proof lines "
                    f"found in logs under {device_dir}."
                ),
            }
        )

    # Strip internal thumbnail fingerprints before persisting JSON
    clean_shots = [
        {k: v for k, v in r.items() if k != "_fingerprint"} for r in screenshot_reports
    ]
    blank_count = sum(1 for r in clean_shots if r.get("is_blank_or_solid"))
    contrast_fail_count = sum(
        1 for r in clean_shots if r.get("decoded") and not r.get("status_bar_contrast_ok")
    )
    overall_passed = len(device_defects) == 0

    dev_name, os_ver = split_device_string(device_key)
    return {
        "platform": platform,
        "device": dev_name,
        "device_key": device_key,
        "os_version": os_ver,
        "brand": classify_brand(dev_name, platform),
        "form_factor": classify_form_factor(dev_name),
        "status": "passed" if overall_passed else "failed",
        "passed": sum(1 for r in clean_shots if r.get("passed")),
        "failed": len(device_defects),
        "total_tests": max(len(clean_shots), 1),
        "screenshots_count": len(clean_shots),
        "blank_screens_count": blank_count,
        "status_bar_contrast_failures": contrast_fail_count,
        "palette_differentiation": palette_diff,
        "studio_differentiation": studio_diversity,
        "zero_egress_verified": egress_audit["zero_egress_verified"],
        "egress_audit": egress_audit,
        "defects": device_defects,
        "screenshots": clean_shots,
    }


# ---------------------------------------------------------------------------
# Honest Failure Harvester -> FunctionGemma RSI Counterexample JSONL
# ---------------------------------------------------------------------------

VIOLATION_TO_INVARIANT: Dict[str, str] = {
    "blank_or_solid_screen": "layer4_non_blank_rendered_frame",
    "status_bar_light_mode_contrast_defect": "layer4_light_mode_status_bar_wcag_contrast",
    "status_bar_dark_mode_contrast_defect": "layer4_dark_mode_status_bar_wcag_contrast",
    "palette_luminance_delta_below_threshold": "layer4_fresh_styles_dark_light_delta_ge_025",
    "expected_light_palette_rendered_dark": "layer4_palette_polarity_fidelity",
    "expected_dark_palette_rendered_light": "layer4_palette_polarity_fidelity",
    "studio_navigation_frozen": "layer4_unified_studio_rail_navigation_liveness",
    "zero_egress_violation": "layer0_strict_zero_byte_cloud_egress",
    "missing_zero_egress_proof": "layer0_honest_zero_egress_telemetry",
    "corrupt_or_unreadable_png": "layer4_screenshot_artifact_integrity",
    "missing_device_screenshots": "layer4_screenshot_artifact_integrity",
    "instrumentation_test_failure": "layer4_real_device_e2e_pass",
}


def harvest_visual_counterexamples(
    device_records: Dict[str, Dict[str, Any]],
    *,
    scope: str = "release_training",
    user: str = "",
    key: str = "",
) -> List[Dict[str, Any]]:
    """Harvest real visual/contrast/palette/egress failures into FunctionGemma RSI JSONL rows."""
    rows: List[Dict[str, Any]] = []
    for device_key in sorted(device_records.keys()):
        rec = device_records[device_key]
        platform = str(rec.get("platform") or "android")
        defects = list(rec.get("defects") or [])
        for idx, defect in enumerate(defects):
            violation = str(defect.get("violation_kind") or "visual_defect")
            studio_or_anchor = str(defect.get("studio_id") or "live_ui_sculptor")
            screenshot_name = defect.get("screenshot")
            raw_detail = sanitize_text(str(defect.get("detail") or ""), user, key)
            # Redact any accidental email/IP/token literals
            scrubbed_detail = re.sub(
                r"\b[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}\b",
                "[REDACTED_EMAIL]",
                raw_detail,
            )
            prompt_template = (
                f"Audit {platform} device <DEVICE_CLASS> rendering '{studio_or_anchor}' "
                f"and remediate '{violation}' while keeping strict 0 B cloud egress."
            )
            digest = hashlib.sha256(
                f"layer4_native_visual_and_a11y|{studio_or_anchor}|{violation}|{device_key}|{idx}".encode(
                    "utf-8"
                )
            ).hexdigest()[:10]
            cx_id = f"cx_layer4_native_visual_and_a11y_{violation}_{digest}"
            rows.append(
                {
                    "counterexample_id": cx_id,
                    "wave": WAVE_NAME,
                    "tag": ["layer4_native_visual_and_a11y", studio_or_anchor, violation],
                    "sensory_layer": "layer4_native_visual_and_a11y",
                    "anchor_app": studio_or_anchor,
                    "violation_kind": violation,
                    "severity": str(defect.get("severity") or "high"),
                    "target_invariant": VIOLATION_TO_INVARIANT.get(
                        violation, "layer4_visual_quality_contract"
                    ),
                    "platform": platform,
                    "device_key": device_key,
                    "screenshot": screenshot_name,
                    "scope": scope,
                    "storage_sink": "verified_release_counterexample_pool",
                    "pii_redacted": True,
                    "parametric_template": {
                        "prompt_template": prompt_template,
                        "failure_detail": scrubbed_detail,
                        "observed_output": f"status=failed violation={violation}",
                        "expected_behavior": (
                            f"Satisfy {VIOLATION_TO_INVARIANT.get(violation, 'visual_contract')} "
                            f"with 0 B cloud egress across compact, foldable, and tablet silicon."
                        ),
                        "sensory_stimulus": f"wave7_screenshot:{screenshot_name or 'session_log'}",
                    },
                }
            )
    return rows


# ---------------------------------------------------------------------------
# Report & Summary Writers
# ---------------------------------------------------------------------------


def render_wave7_markdown_report(summary: Dict[str, Any]) -> str:
    """Render an honest, structured Wave 7 visual validation Markdown report."""
    lines: List[str] = []
    lines.append("# BrowserStack Wave 7 — Apps, Studios #7–#10 & Fresh Styles Visual Audit")
    lines.append("")
    lines.append(f"- **Schema Version:** `{summary.get('schema_version')}`")
    lines.append(f"- **Timestamp (UTC):** `{summary.get('timestamp_utc')}`")
    lines.append(f"- **Mode:** `{summary.get('mode')}`")
    lines.append(f"- **Trust State:** `{summary.get('trust_state')}`")
    lines.append(
        f"- **Devices Audited:** `{summary.get('devices_passing', 0)}/"
        f"{summary.get('devices_total', 0)}` passing"
    )
    lines.append(
        f"- **Strict 0 B Cloud Egress Verified:** "
        f"`{summary.get('all_devices_zero_cloud_egress_verified')}`"
    )
    lines.append(
        f"- **RSI Counterexamples Harvested:** "
        f"`{summary.get('harvested_counterexamples_count', 0)}`"
    )
    lines.append("")

    resolutions = summary.get("device_resolution") or {}
    if resolutions:
        lines.append("## Target Real-Device Resolution Matrix")
        lines.append("")
        lines.append(
            "| Platform | Slot | Requested | Resolved | Brand | Form Factor | Resolution Status |"
        )
        lines.append("|---|---|---|---|---|---|---|")
        for plat in ("android", "ios"):
            for row in resolutions.get(plat) or []:
                lines.append(
                    f"| {plat} | `{row.get('slot_id')}` | {row.get('requested_device')} | "
                    f"{row.get('resolved_device') or 'UNRESOLVED'} | "
                    f"{row.get('resolved_brand') or '-'} | "
                    f"{row.get('resolved_form_factor') or '-'} | "
                    f"`{row.get('resolution_status')}` |"
                )
        lines.append("")

        gap_notes = [
            f"- `{row.get('slot_id')}`: {row.get('catalog_gap_note')}"
            for plat in ("android", "ios")
            for row in (resolutions.get(plat) or [])
            if row.get("catalog_gap_note")
        ]
        if gap_notes:
            lines.append("### Honest Catalog Availability Notes")
            lines.append("")
            lines.extend(gap_notes)
            lines.append("")

    devices = summary.get("devices") or {}
    if devices:
        lines.append("## Per-Device Visual Quality & Zero-Egress Matrix")
        lines.append("")
        lines.append(
            "| Device | Platform | Status | PNGs | Blank | Status-Bar Contrast Fails | "
            "Dark/Light ΔY | Studios | 0 B Egress |"
        )
        lines.append("|---|---|---|---:|---:|---:|---:|---:|---|")
        for dev_key in sorted(devices.keys()):
            d = devices[dev_key]
            pd = d.get("palette_differentiation") or {}
            delta_str = (
                f"{pd['luminance_delta']:.3f}"
                if isinstance(pd.get("luminance_delta"), (int, float))
                else "n/a"
            )
            sd = d.get("studio_differentiation") or {}
            studios_cnt = len(sd.get("distinct_studios_captured") or [])
            lines.append(
                f"| {dev_key} | {d.get('platform')} | `{d.get('status')}` | "
                f"{d.get('screenshots_count', 0)} | {d.get('blank_screens_count', 0)} | "
                f"{d.get('status_bar_contrast_failures', 0)} | {delta_str} | "
                f"{studios_cnt} | `{d.get('zero_egress_verified')}` |"
            )
        lines.append("")

    cx_count = int(summary.get("harvested_counterexamples_count", 0))
    if cx_count > 0:
        lines.append("## Harvested Defects (FunctionGemma RSI Counterexamples)")
        lines.append("")
        for dev_key in sorted(devices.keys()):
            for defect in devices[dev_key].get("defects") or []:
                lines.append(
                    f"- **{dev_key}** [`{defect.get('violation_kind')}` / "
                    f"{defect.get('severity')}]: {defect.get('detail')}"
                )
        lines.append("")

    return "\n".join(lines).rstrip() + "\n"


def write_wave7_outputs(
    output_dir: pathlib.Path,
    summary: Dict[str, Any],
    counterexamples: Sequence[Dict[str, Any]],
    *,
    user: str = "",
    key: str = "",
) -> Dict[str, pathlib.Path]:
    """Write sanitized `summary.json`, `report.md`, and `rsi_counterexamples.jsonl`."""
    output_dir.mkdir(parents=True, exist_ok=True)
    summary_path = output_dir / "summary.json"
    report_path = output_dir / "report.md"
    cx_path = output_dir / "rsi_counterexamples.jsonl"

    summary_json = sanitize_text(json.dumps(summary, indent=2, sort_keys=False), user, key)
    summary_path.write_text(summary_json + "\n", encoding="utf-8")

    report_md = sanitize_text(render_wave7_markdown_report(summary), user, key)
    report_path.write_text(report_md, encoding="utf-8")

    cx_lines = [
        sanitize_text(json.dumps(row, sort_keys=True), user, key) for row in counterexamples
    ]
    cx_path.write_text(
        ("\n".join(cx_lines) + "\n") if cx_lines else "",
        encoding="utf-8",
    )
    return {
        "summary_json": summary_path,
        "report_md": report_path,
        "rsi_counterexamples_jsonl": cx_path,
    }


# ---------------------------------------------------------------------------
# Live BrowserStack App Automate Orchestration (Espresso v2 & XCUITest v2)
# ---------------------------------------------------------------------------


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
        cmd.extend(["-o", str(out_file), "-w", "\n%{http_code}"])
    else:
        cmd.extend(["-w", "\n%{http_code}"])
    cmd.append(clean_url)

    last_err = ""
    for attempt in range(1, 4):
        proc = subprocess.run(cmd, input=stdin_data, text=True, capture_output=True)
        if proc.returncode == 0:
            if out_file is not None:
                code = (
                    int(proc.stdout.strip().splitlines()[-1])
                    if proc.stdout.strip()
                    else 0
                )
                if code in (429, 500, 502, 503, 504) and attempt < 3:
                    time.sleep(6 * attempt)
                    continue
                return code, ""
            parts = proc.stdout.rsplit("\n", 1)
            body = parts[0] if len(parts) == 2 else ""
            code = (
                int(parts[1].strip())
                if len(parts) == 2 and parts[1].strip().isdigit()
                else 0
            )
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


def _download_asset(url: str, out_file: pathlib.Path, user: str, key: str) -> bool:
    clean = url.split("#", 1)[0]
    use_auth = "browserstack.com" in urllib.parse.urlparse(clean).netloc
    for attempt in range(1, 5):
        code, _ = _curl_call(
            "GET", clean, user, key, out_file=out_file, timeout=240, use_auth=use_auth
        )
        if code == 200 and out_file.exists() and out_file.stat().st_size > 1024:
            return True
        code2, _ = _curl_call(
            "GET", clean, user, key, out_file=out_file, timeout=240, use_auth=not use_auth
        )
        if code2 == 200 and out_file.exists() and out_file.stat().st_size > 1024:
            return True
        time.sleep(4 * attempt)
    return False


def _fetch_text_asset(url: str, user: str, key: str) -> Optional[str]:
    clean = url.split("#", 1)[0]
    use_auth = "browserstack.com" in urllib.parse.urlparse(clean).netloc
    code, body = _curl_call("GET", clean, user, key, timeout=120, use_auth=use_auth)
    if code == 200 and body:
        return body
    code2, body2 = _curl_call("GET", clean, user, key, timeout=120, use_auth=not use_auth)
    if code2 == 200 and body2:
        return body2
    return None


def _extract_sessions(build_json: Dict[str, Any]) -> List[Dict[str, Any]]:
    found: List[Dict[str, Any]] = []
    devices = build_json.get("devices")
    if isinstance(devices, dict):
        for dev, info in devices.items():
            if isinstance(info, dict):
                sid = info.get("session_id") or info.get("id")
                if sid:
                    found.append({"device": dev, "session_id": sid, "info": info})
                for sub in info.get("sessions") or []:
                    if isinstance(sub, dict) and sub.get("id"):
                        found.append({"device": dev, "session_id": sub["id"], "info": sub})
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
                found.append({"device": dev, "session_id": sid, "info": item})
            for sub in item.get("sessions") or []:
                if isinstance(sub, dict) and sub.get("id"):
                    found.append({"device": dev, "session_id": sub["id"], "info": sub})
    seen: Set[str] = set()
    uniq: List[Dict[str, Any]] = []
    for s in found:
        if s["session_id"] not in seen:
            seen.add(s["session_id"])
            uniq.append(s)
    return uniq


def _iter_testcases(detail: Dict[str, Any]) -> List[Dict[str, Any]]:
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
                    tc_copy = dict(tc)
                    if cls_name and not tc_copy.get("class"):
                        tc_copy["class"] = cls_name
                    out.append(tc_copy)
        else:
            out.append(item)
    return out


def _extract_video_frame(mp4_path: pathlib.Path, ts_sec: float, out_png: pathlib.Path) -> bool:
    target = max(0.0, ts_sec)
    # Hybrid fast+accurate seek: coarse keyframe seek 10s early, then frame-accurate post-input seek.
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


def _match_receipt_to_testcase(
    rec: Dict[str, Any],
    rec_idx: int,
    tcs: Sequence[Dict[str, Any]],
) -> Optional[Dict[str, Any]]:
    """Map a Wave 7 receipt (`suite`) to its corresponding BrowserStack testcase record."""
    if not tcs:
        return None
    suite = str(rec.get("suite") or "").lower()
    suite_keywords = {
        "unified_studio_rail": ("unifiedstudiorail", "studiorail", "studio_rail"),
        "customize_sheet": ("customizeappsheet", "customizesheet", "customize"),
        "fresh_styles": ("freshstyles", "darkvslight", "dark_vs_light", "sculptor"),
    }
    for key, needles in suite_keywords.items():
        if key in suite:
            for tc in tcs:
                tc_name = str(tc.get("name") or tc.get("test") or "").lower()
                if any(n in tc_name for n in needles):
                    return tc
    if 0 <= rec_idx < len(tcs):
        return tcs[rec_idx]
    return None


def _extract_aligned_milestone_frames(
    mp4_path: pathlib.Path,
    tcs: Sequence[Dict[str, Any]],
    receipts: Sequence[Dict[str, Any]],
    shots_dir: pathlib.Path,
    dur: float,
) -> bool:
    """Align each test's relative `elapsed_sec` milestones to BrowserStack's `#t=t0,t1` video window.

    Extracts each test's `[t0, t1 + 4s]` window once at 2 fps (0.5s grid) and solves for the
    single scalar clock offset `base_t` minimizing joint `(mean_luminance, std_luminance)` error
    across all milestones of that test (ignoring blank launch splash frames), preserving exact
    relative inter-milestone timing inside the real captured MP4.
    """
    extracted_any = False
    seen_suites: Set[str] = set()
    max_tc_t1 = 0.0
    for tc_item in tcs:
        f_tmp = _parse_video_fragment(str(tc_item.get("video") or ""))
        if f_tmp:
            max_tc_t1 = max(max_tc_t1, f_tmp[1])
    global_lead_in = max(0.0, dur - max_tc_t1) if (dur > 1.0 and max_tc_t1 > 1.0) else 0.0

    for rec_idx, rec in enumerate(receipts):
        milestones = [m for m in (rec.get("milestones") or []) if isinstance(m, dict)]
        if not milestones:
            continue
        suite_sig = f"{rec.get('suite') or rec_idx}:{','.join(str(m.get('name')) for m in milestones)}"
        if suite_sig in seen_suites:
            continue
        seen_suites.add(suite_sig)
        tc = _match_receipt_to_testcase(rec, rec_idx, tcs)
        frag = _parse_video_fragment(str(tc.get("video") or "")) if tc else None
        max_rel = max(float(m.get("elapsed_sec", 0.0)) for m in milestones)
        min_rel = min(float(m.get("elapsed_sec", 0.0)) for m in milestones)
        base_t = 0.0
        if frag and dur > 1.0:
            t0_f, t1_f = frag
            seg_start = max(0.0, t0_f - 2.0)
            seg_end = min(dur, max(t1_f + global_lead_in + 12.0, t0_f + global_lead_in + max_rel + 12.0))
            seg_len = max(1.0, seg_end - seg_start)
            coarse = max(0.0, seg_start - 10.0)
            fine = seg_start - coarse
            with tempfile.TemporaryDirectory(prefix="sw_w7_align_") as td:
                td_path = pathlib.Path(td)
                ff_cmd = ["ffmpeg", "-y", "-v", "error"]
                if coarse > 0.0:
                    ff_cmd.extend(["-ss", f"{coarse:.2f}"])
                ff_cmd.extend(["-i", str(mp4_path)])
                if fine > 0.0:
                    ff_cmd.extend(["-ss", f"{fine:.2f}"])
                ff_cmd.extend(
                    [
                        "-t",
                        f"{seg_len:.2f}",
                        "-vf",
                        "fps=2,scale=160:-1",
                        str(td_path / "f_%04d.png"),
                    ]
                )
                proc = subprocess.run(ff_cmd, capture_output=True, text=True)
                grid_stats: List[Tuple[float, float]] = []
                if proc.returncode == 0:
                    for fp in sorted(td_path.glob("f_*.png")):
                        try:
                            grid_stats.append(_fast_luma_mean_std(decode_png_bytes(fp.read_bytes())))
                        except Exception:
                            grid_stats.append((0.5, 0.0))
                if grid_stats:
                    lo = max(0.0, t0_f - 1.0)
                    hi = max(lo, seg_end - max_rel + 0.5)
                    best_score = 1e9
                    best_base = t0_f
                    cand = lo
                    while cand <= hi + 0.01:
                        score = 0.0
                        for m in milestones:
                            m_rel = float(m.get("elapsed_sec", 0.0))
                            idx = int(round(((cand + m_rel) - seg_start) * 2.0))
                            idx = max(0, min(len(grid_stats) - 1, idx))
                            my, sy = grid_stats[idx]
                            ty = float(m.get("mean_luminance", 0.5))
                            ts_std = float(m.get("std_luminance", 0.15))
                            score += abs(my - ty) + 0.75 * abs(sy - ts_std)
                            if sy < 0.04 and ts_std >= 0.08:
                                score += 0.60  # penalize solid launch splash frames
                        if score < best_score:
                            best_score = score
                            best_base = cand
                        cand += 0.5
                    base_t = best_base
                else:
                    base_t = t0_f
        for ms in milestones:
            ms_name = slugify(str(ms.get("name") or "milestone"))
            rel_sec = float(ms.get("elapsed_sec", 0.0))
            raw_ts = base_t + rel_sec
            ts = min(max(0.4, raw_ts), max(0.4, dur - 0.25)) if dur > 0 else raw_ts
            if _extract_video_frame(mp4_path, ts, shots_dir / f"{ms_name}.png"):
                extracted_any = True
    return extracted_any


def _parse_video_fragment(url: str) -> Optional[Tuple[float, float]]:
    m = re.search(r"#t=(\d+(?:\.\d+)?)(?:,(\d+(?:\.\d+)?))?", url)
    if not m:
        return None
    t0 = float(m.group(1))
    t1 = float(m.group(2)) if m.group(2) else t0 + 15.0
    return t0, t1


def _upload_artifact(
    api_base: str,
    endpoint: str,
    file_path: pathlib.Path,
    response_key: str,
    user: str,
    key: str,
) -> str:
    if not file_path.is_file():
        raise FileNotFoundError(f"Required artifact not found: {file_path}")
    code, body = _curl_call(
        "POST",
        f"{api_base}/{endpoint}",
        user,
        key,
        form_file=file_path,
        timeout=600,
    )
    parsed = json.loads(body) if body.strip() else {}
    url = parsed.get(response_key)
    if code not in (200, 201) or not url:
        raise RuntimeError(
            f"Upload to {api_base}/{endpoint} failed (HTTP {code}): "
            f"{sanitize_text(body, user, key)[:400]}"
        )
    return str(url)


def execute_live_platform_wave(
    *,
    platform: str,
    app_artifact: pathlib.Path,
    test_artifact: pathlib.Path,
    resolved_slots: Sequence[Dict[str, Any]],
    output_dir: pathlib.Path,
    user: str,
    key: str,
    batch_size: int = 2,
    min_palette_delta: float = 0.25,
    min_status_bar_contrast: float = 3.0,
) -> Tuple[List[Dict[str, Any]], Dict[str, Dict[str, Any]]]:
    """Upload artifacts, run 2-device batches, download screenshots/logs, and audit visually."""
    plat = platform.strip().lower()
    api_base = ESPRESSO_API if plat == "android" else XCUITEST_API

    target_devices = [
        str(r["resolved_device"])
        for r in resolved_slots
        if r.get("resolved_device")
    ]
    if not target_devices:
        raise RuntimeError(f"No resolved {plat} devices available to execute Wave 7.")

    app_url = _upload_artifact(api_base, "app", app_artifact, "app_url", user, key)
    suite_url = _upload_artifact(
        api_base, "test-suite", test_artifact, "test_suite_url", user, key
    )

    builds_meta: List[Dict[str, Any]] = []
    device_results: Dict[str, Dict[str, Any]] = {}
    step = max(1, batch_size)

    for b_idx, start in enumerate(range(0, len(target_devices), step), 1):
        batch_devs = target_devices[start : start + step]
        payload: Dict[str, Any] = {
            "app": app_url,
            "testSuite": suite_url,
            "devices": batch_devs,
            "deviceLogs": True,
            "video": True,
            "networkLogs": False,
            "project": f"Selfware-v0.9.17-Wave7-AppsAndStylesVisual-{plat.upper()}",
            "buildTag": f"wave7-{plat}-b{b_idx}",
        }
        if plat == "android":
            payload["class"] = list(DEFAULT_ANDROID_TEST_CLASSES)
        else:
            payload["only-testing"] = list(DEFAULT_IOS_ONLY_TESTING)

        code, body = _curl_call(
            "POST", f"{api_base}/build", user, key, json_body=payload, timeout=120
        )
        resp = json.loads(body) if body.strip() else {}
        build_id = resp.get("build_id")
        if code not in (200, 201) or not build_id:
            raise RuntimeError(
                f"Wave 7 {plat} batch {b_idx} launch failed ({code}): "
                f"{sanitize_text(body, user, key)[:400]}"
            )

        dash_url = f"https://app-automate.browserstack.com/dashboard/v2/builds/{build_id}"
        t0 = time.time()
        build_json: Dict[str, Any] = {}
        while True:
            time.sleep(10)
            _, bs_body = _curl_call(
                "GET", f"{api_base}/builds/{build_id}", user, key, timeout=60
            )
            build_json = json.loads(bs_body) if bs_body.strip() else {}
            st = str(build_json.get("status", "")).lower()
            if st in ("passed", "failed", "error", "timedout", "done"):
                break
            if time.time() - t0 > 1200:
                raise TimeoutError(f"Wave 7 {plat} batch {b_idx} timed out after 1200s")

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

        for sess in _extract_sessions(build_json):
            dev_key = str(sess["device"])
            sid = str(sess["session_id"])
            dev_dir = output_dir / f"{plat}_{slugify(dev_key)}"
            shots_dir = dev_dir / "screenshots"
            shots_dir.mkdir(parents=True, exist_ok=True)

            cd, bd = _curl_call(
                "GET",
                f"{api_base}/builds/{build_id}/sessions/{sid}",
                user,
                key,
                timeout=90,
            )
            detail = json.loads(bd) if cd == 200 and bd.strip() else {}
            (dev_dir / "session_detail.json").write_text(
                sanitize_text(json.dumps(detail, indent=2), user, key),
                encoding="utf-8",
            )

            tcs = _iter_testcases(detail)
            log_urls: List[Tuple[str, str]] = []
            screenshot_urls: List[str] = []
            video_url = detail.get("video") or detail.get("video_url")

            for k in ("device_logs", "deviceLogs", "device_log"):
                if isinstance(detail.get(k), str) and detail[k].startswith("http"):
                    log_urls.append(("device", detail[k]))
            for k in ("instrumentation_log", "test_logs", "logs"):
                if isinstance(detail.get(k), str) and detail[k].startswith("http"):
                    log_urls.append(("instrumentation", detail[k]))

            tc_failures: List[Dict[str, Any]] = []
            tc_passed_count = 0
            for tc_idx, tc in enumerate(tcs):
                tc_name = str(tc.get("test") or tc.get("name") or f"tc_{tc_idx}")
                tc_status = str(tc.get("status", "")).lower()
                if tc_status == "passed":
                    tc_passed_count += 1
                elif tc_status in ("failed", "error", "timedout"):
                    tc_failures.append(
                        {
                            "violation_kind": "instrumentation_test_failure",
                            "severity": "critical",
                            "screenshot": None,
                            "studio_id": tc_name,
                            "detail": sanitize_text(
                                str(tc.get("failure_reason") or tc.get("failure") or tc_status),
                                user,
                                key,
                            )[:400],
                        }
                    )
                if not video_url and isinstance(tc.get("video"), str):
                    video_url = tc["video"]
                for lk, kind in (
                    ("device_log", "device"),
                    ("device_logs", "device"),
                    ("instrumentation_log", "instrumentation"),
                    ("test_logs", "instrumentation"),
                ):
                    u = tc.get(lk)
                    if isinstance(u, str) and u.startswith("http"):
                        log_urls.append((kind, u))
                if isinstance(tc.get("screenshots"), list):
                    for su in tc["screenshots"]:
                        if isinstance(su, str) and su.startswith("http"):
                            screenshot_urls.append(su)

            combined_logs: List[str] = []
            for idx_l, (kind, url) in enumerate(log_urls, 1):
                txt = _fetch_text_asset(url, user, key)
                if txt:
                    clean = sanitize_text(txt, user, key)
                    (dev_dir / f"{kind}_{idx_l:02d}.log").write_text(clean, encoding="utf-8")
                    combined_logs.append(clean)

            for idx_s, su in enumerate(screenshot_urls, 1):
                _download_asset(su, shots_dir / f"bs_direct_{idx_s:02d}.png", user, key)

            # Extract milestone PNGs from HD session video when receipts provide timestamps
            if isinstance(video_url, str) and video_url.startswith("http"):
                mp4_path = dev_dir / "session_video.mp4"
                if _download_asset(video_url, mp4_path, user, key):
                    dur = _probe_video_duration(mp4_path)
                    egress_tmp = verify_zero_egress_from_logs(combined_logs)
                    extracted_any = _extract_aligned_milestone_frames(
                        mp4_path,
                        tcs,
                        egress_tmp.get("receipts") or [],
                        shots_dir,
                        dur,
                    )
                    if not extracted_any and dur > 1.0:
                        for tc_idx, tc in enumerate(tcs, 1):
                            frag = _parse_video_fragment(str(tc.get("video") or ""))
                            if frag:
                                t0_f, t1_f = frag
                                tc_slug = slugify(str(tc.get("test") or tc.get("name") or f"tc_{tc_idx}"))
                                mid_ts = min(max(0.3, (t0_f + t1_f) * 0.5), max(0.3, dur - 0.2))
                                _extract_video_frame(mp4_path, mid_ts, shots_dir / f"{tc_idx:02d}_{tc_slug}.png")

            dev_audit = audit_device_directory(
                dev_key,
                dev_dir,
                platform=plat,
                min_palette_delta=min_palette_delta,
                min_status_bar_contrast=min_status_bar_contrast,
                require_egress_proof=True,
            )
            if tc_failures:
                dev_audit["defects"].extend(tc_failures)
                dev_audit["status"] = "failed"
                dev_audit["failed"] = len(dev_audit["defects"])
            dev_audit["build_id"] = build_id
            dev_audit["dashboard_url"] = dash_url
            dev_audit["session_id"] = sid
            dev_audit["testcases_passed"] = tc_passed_count
            dev_audit["testcases_total"] = len(tcs)
            device_results[dev_key] = dev_audit

    return builds_meta, device_results


# ---------------------------------------------------------------------------
# Offline Directory Audit Mode (`--audit-dir`)
# ---------------------------------------------------------------------------


def infer_platform_from_device_dir_name(name: str) -> str:
    low = name.lower()
    if low.startswith("ios_") or "iphone" in low or "ipad" in low:
        return "ios"
    return "android"


def run_audit_dir_mode(
    audit_dir: pathlib.Path,
    output_dir: pathlib.Path,
    *,
    min_palette_delta: float = 0.25,
    min_status_bar_contrast: float = 3.0,
    require_egress_proof: bool = True,
) -> Tuple[Dict[str, Any], List[Dict[str, Any]]]:
    """Audit all per-device subdirectories (or a single flat directory) under `audit_dir`."""
    if not audit_dir.is_dir():
        raise FileNotFoundError(f"Audit directory does not exist: {audit_dir}")

    subdirs = sorted(p for p in audit_dir.iterdir() if p.is_dir() and not p.name.startswith("."))
    direct_pngs = sorted(p for p in audit_dir.glob("*.png") if p.is_file())

    device_records: Dict[str, Dict[str, Any]] = {}
    if subdirs and not direct_pngs:
        for dpath in subdirs:
            dev_key = dpath.name
            meta_path = dpath / "device_meta.json"
            platform = infer_platform_from_device_dir_name(dev_key)
            if meta_path.is_file():
                try:
                    meta = json.loads(meta_path.read_text(encoding="utf-8"))
                    dev_key = str(meta.get("device_key") or dev_key)
                    platform = str(meta.get("platform") or platform)
                except ValueError:
                    pass
            device_records[dev_key] = audit_device_directory(
                dev_key,
                dpath,
                platform=platform,
                min_palette_delta=min_palette_delta,
                min_status_bar_contrast=min_status_bar_contrast,
                require_egress_proof=require_egress_proof,
            )
    else:
        dev_key = audit_dir.name
        platform = infer_platform_from_device_dir_name(dev_key)
        device_records[dev_key] = audit_device_directory(
            dev_key,
            audit_dir,
            platform=platform,
            min_palette_delta=min_palette_delta,
            min_status_bar_contrast=min_status_bar_contrast,
            require_egress_proof=require_egress_proof,
        )

    counterexamples = harvest_visual_counterexamples(device_records)
    passing_devices = sum(1 for d in device_records.values() if d.get("status") == "passed")
    all_zero_egress = bool(device_records) and all(
        d.get("zero_egress_verified") is True for d in device_records.values()
    )
    trust_state = (
        "offline_png_audit_verified"
        if passing_devices == len(device_records) and len(device_records) > 0
        else "failed_with_defects"
    )

    summary: Dict[str, Any] = {
        "schema_version": SCHEMA_VERSION,
        "wave": WAVE_NAME,
        "timestamp_utc": dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "mode": "audit_dir",
        "audit_source_dir": str(audit_dir),
        "trust_state": trust_state,
        "devices_total": len(device_records),
        "devices_passing": passing_devices,
        "devices_failing": len(device_records) - passing_devices,
        "all_devices_zero_cloud_egress_verified": all_zero_egress,
        "harvested_counterexamples_count": len(counterexamples),
        "devices": device_records,
    }
    write_wave7_outputs(output_dir, summary, counterexamples)
    return summary, counterexamples


# ---------------------------------------------------------------------------
# Dry-Run Mode (`--dry-run`)
# ---------------------------------------------------------------------------


def load_offline_catalog_file(path: pathlib.Path, platform: str) -> List[AvailableDevice]:
    raw = json.loads(path.read_text(encoding="utf-8"))
    return parse_available_devices_payload(raw, platform)


def run_dry_run_mode(
    output_dir: pathlib.Path,
    *,
    catalog_file: Optional[pathlib.Path] = None,
    resolve_live_catalog: bool = False,
) -> Dict[str, Any]:
    """Build Wave 7 device plan without uploading artifacts or starting BrowserStack builds."""
    android_avail: Optional[List[AvailableDevice]] = None
    ios_avail: Optional[List[AvailableDevice]] = None
    catalog_sources: Dict[str, str] = {}
    user = key = ""

    if catalog_file is not None:
        android_avail = load_offline_catalog_file(catalog_file, "android")
        ios_avail = load_offline_catalog_file(catalog_file, "ios")
        catalog_sources = {
            "android": f"offline_file:{catalog_file}",
            "ios": f"offline_file:{catalog_file}",
        }
    elif resolve_live_catalog:
        user, key = load_credentials_from_env()
        android_avail, a_src = fetch_available_devices_live("android", user, key)
        ios_avail, i_src = fetch_available_devices_live("ios", user, key)
        catalog_sources = {"android": a_src, "ios": i_src}
    else:
        catalog_sources = {
            "android": "unverified_offline_plan",
            "ios": "unverified_offline_plan",
        }

    android_res = resolve_target_devices(
        WAVE7_ANDROID_SLOTS,
        android_avail,
        platform="android",
        allow_unverified_plan=(android_avail is None),
    )
    ios_res = resolve_target_devices(
        WAVE7_IOS_SLOTS,
        ios_avail,
        platform="ios",
        allow_unverified_plan=(ios_avail is None),
    )

    summary: Dict[str, Any] = {
        "schema_version": SCHEMA_VERSION,
        "wave": WAVE_NAME,
        "timestamp_utc": dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "mode": "dry_run",
        "trust_state": (
            "dry_run_catalog_resolved"
            if (android_avail is not None and ios_avail is not None)
            else "dry_run_plan_only"
        ),
        "catalog_sources": catalog_sources,
        "android_test_classes": list(DEFAULT_ANDROID_TEST_CLASSES),
        "ios_only_testing": list(DEFAULT_IOS_ONLY_TESTING),
        "device_resolution": {
            "android": android_res,
            "ios": ios_res,
        },
        "devices_total": 0,
        "devices_passing": 0,
        "devices_failing": 0,
        "all_devices_zero_cloud_egress_verified": False,
        "harvested_counterexamples_count": 0,
        "devices": {},
    }
    write_wave7_outputs(output_dir, summary, [], user=user, key=key)
    return summary


# ---------------------------------------------------------------------------
# CLI Entrypoint
# ---------------------------------------------------------------------------


def build_arg_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description=(
            "BrowserStack Wave 7 Real-Device Visual Validation Harness & "
            "Pure-Python Automated PNG Defect Auditor."
        )
    )
    parser.add_argument(
        "--dry-run",
        action="store_true",
        help="Resolve Wave 7 target device matrices and write dry-run summary/report without live uploads.",
    )
    parser.add_argument(
        "--audit-dir",
        type=pathlib.Path,
        default=None,
        help="Run pure-Python PNG visual & zero-egress auditor over a local screenshot directory.",
    )
    parser.add_argument(
        "--execute-android",
        action="store_true",
        help="Upload Android APK + androidTest APK and run live BrowserStack Espresso v2 Wave 7.",
    )
    parser.add_argument(
        "--execute-ios",
        action="store_true",
        help="Upload iOS IPA + XCUITest Runner ZIP and run live BrowserStack XCUITest v2 Wave 7.",
    )
    parser.add_argument(
        "--output-dir",
        type=pathlib.Path,
        default=pathlib.Path(WAVE_NAME),
        help="Directory where summary.json, report.md, and rsi_counterexamples.jsonl are written.",
    )
    parser.add_argument(
        "--catalog-file",
        type=pathlib.Path,
        default=None,
        help="Optional local BrowserStack devices catalog JSON for offline/hermetic resolution.",
    )
    parser.add_argument(
        "--resolve-live-catalog",
        action="store_true",
        help="During --dry-run, query BrowserStack /devices APIs using env credentials.",
    )
    parser.add_argument(
        "--app-apk",
        type=pathlib.Path,
        default=pathlib.Path(
            "mobile/android/SelfwareSubstrate/app/build/outputs/apk/debug/app-debug.apk"
        ),
        help="Path to Android app-debug.apk for --execute-android.",
    )
    parser.add_argument(
        "--test-apk",
        type=pathlib.Path,
        default=pathlib.Path(
            "mobile/android/SelfwareSubstrate/app/build/outputs/apk/androidTest/debug/app-debug-androidTest.apk"
        ),
        help="Path to Android app-debug-androidTest.apk for --execute-android.",
    )
    parser.add_argument(
        "--ipa-path",
        type=pathlib.Path,
        default=pathlib.Path("/tmp/sw-wave7-ios-dd/pkg/SelfwareSubstrate-ios-arm64.ipa"),
        help="Path to unsigned arm64 IPA for --execute-ios.",
    )
    parser.add_argument(
        "--runner-zip",
        type=pathlib.Path,
        default=pathlib.Path(
            "/tmp/sw-wave7-ios-dd/pkg/SelfwareSubstrateRealDeviceUITests-Runner.zip"
        ),
        help="Path to XCUITest Runner ZIP for --execute-ios.",
    )
    parser.add_argument(
        "--batch-size",
        type=int,
        default=2,
        help="Parallel BrowserStack devices per build batch (default: 2).",
    )
    parser.add_argument(
        "--min-palette-delta",
        type=float,
        default=0.25,
        help="Minimum Light-vs-Dark Fresh Styles luminance delta (default: 0.25).",
    )
    parser.add_argument(
        "--min-status-bar-contrast",
        type=float,
        default=3.0,
        help="Minimum WCAG 2.1 contrast ratio in the top status-bar band (default: 3.0).",
    )
    parser.add_argument(
        "--no-require-egress-proof",
        action="store_true",
        help="In --audit-dir mode, do not fail when log files are absent (only fail on TX > 0 B).",
    )
    parser.add_argument(
        "--no-fail-on-defect",
        action="store_true",
        help="Exit 0 even if visual defects are detected (still reports failed status honestly).",
    )
    return parser


def main(argv: Optional[Sequence[str]] = None) -> int:
    parser = build_arg_parser()
    args = parser.parse_args(argv)

    if not (args.dry_run or args.audit_dir or args.execute_android or args.execute_ios):
        parser.error(
            "Specify at least one mode: --dry-run, --audit-dir <dir>, "
            "--execute-android, or --execute-ios."
        )

    if args.audit_dir is not None:
        summary, _ = run_audit_dir_mode(
            args.audit_dir,
            args.output_dir,
            min_palette_delta=args.min_palette_delta,
            min_status_bar_contrast=args.min_status_bar_contrast,
            require_egress_proof=not args.no_require_egress_proof,
        )
        print(
            f"[WAVE7 AUDIT] trust_state={summary['trust_state']} "
            f"passing={summary['devices_passing']}/{summary['devices_total']} "
            f"zero_egress={summary['all_devices_zero_cloud_egress_verified']} "
            f"counterexamples={summary['harvested_counterexamples_count']} "
            f"-> {args.output_dir / 'summary.json'}"
        )
        if summary["devices_failing"] > 0 and not args.no_fail_on_defect:
            return 1
        return 0

    if args.dry_run:
        summary = run_dry_run_mode(
            args.output_dir,
            catalog_file=args.catalog_file,
            resolve_live_catalog=args.resolve_live_catalog,
        )
        print(
            f"[WAVE7 DRY-RUN] trust_state={summary['trust_state']} "
            f"android_slots={len(summary['device_resolution']['android'])} "
            f"ios_slots={len(summary['device_resolution']['ios'])} "
            f"-> {args.output_dir / 'summary.json'}"
        )
        return 0

    # Live execution mode (--execute-android and/or --execute-ios)
    user, key = load_credentials_from_env()
    all_builds: List[Dict[str, Any]] = []
    all_devices: Dict[str, Dict[str, Any]] = {}
    resolutions: Dict[str, List[Dict[str, Any]]] = {"android": [], "ios": []}
    catalog_sources: Dict[str, str] = {}

    if args.execute_android:
        if args.catalog_file is not None:
            avail_a = load_offline_catalog_file(args.catalog_file, "android")
            a_src = f"offline_file:{args.catalog_file}"
        else:
            avail_a, a_src = fetch_available_devices_live("android", user, key)
        catalog_sources["android"] = a_src
        res_a = resolve_target_devices(
            WAVE7_ANDROID_SLOTS, avail_a, platform="android", allow_unverified_plan=False
        )
        resolutions["android"] = res_a
        b_meta, dev_res = execute_live_platform_wave(
            platform="android",
            app_artifact=args.app_apk,
            test_artifact=args.test_apk,
            resolved_slots=res_a,
            output_dir=args.output_dir,
            user=user,
            key=key,
            batch_size=args.batch_size,
            min_palette_delta=args.min_palette_delta,
            min_status_bar_contrast=args.min_status_bar_contrast,
        )
        all_builds.extend(b_meta)
        all_devices.update(dev_res)

    if args.execute_ios:
        if args.catalog_file is not None:
            avail_i = load_offline_catalog_file(args.catalog_file, "ios")
            i_src = f"offline_file:{args.catalog_file}"
        else:
            avail_i, i_src = fetch_available_devices_live("ios", user, key)
        catalog_sources["ios"] = i_src
        res_i = resolve_target_devices(
            WAVE7_IOS_SLOTS, avail_i, platform="ios", allow_unverified_plan=False
        )
        resolutions["ios"] = res_i
        b_meta, dev_res = execute_live_platform_wave(
            platform="ios",
            app_artifact=args.ipa_path,
            test_artifact=args.runner_zip,
            resolved_slots=res_i,
            output_dir=args.output_dir,
            user=user,
            key=key,
            batch_size=args.batch_size,
            min_palette_delta=args.min_palette_delta,
            min_status_bar_contrast=args.min_status_bar_contrast,
        )
        all_builds.extend(b_meta)
        all_devices.update(dev_res)

    counterexamples = harvest_visual_counterexamples(all_devices, user=user, key=key)
    passing = sum(1 for d in all_devices.values() if d.get("status") == "passed")
    all_zero = bool(all_devices) and all(
        d.get("zero_egress_verified") is True for d in all_devices.values()
    )
    trust_state = (
        "live_real_device_verified"
        if passing == len(all_devices) and len(all_devices) > 0 and all_zero
        else "failed_with_defects"
    )
    summary = {
        "schema_version": SCHEMA_VERSION,
        "wave": WAVE_NAME,
        "timestamp_utc": dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "mode": "live_execute",
        "trust_state": trust_state,
        "catalog_sources": catalog_sources,
        "device_resolution": resolutions,
        "builds": all_builds,
        "devices_total": len(all_devices),
        "devices_passing": passing,
        "devices_failing": len(all_devices) - passing,
        "all_devices_zero_cloud_egress_verified": all_zero,
        "harvested_counterexamples_count": len(counterexamples),
        "devices": all_devices,
    }
    write_wave7_outputs(args.output_dir, summary, counterexamples, user=user, key=key)
    print(
        f"[WAVE7 LIVE] trust_state={trust_state} passing={passing}/{len(all_devices)} "
        f"zero_egress={all_zero} counterexamples={len(counterexamples)} "
        f"-> {args.output_dir / 'summary.json'}"
    )
    if summary["devices_failing"] > 0 and not args.no_fail_on_defect:
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
