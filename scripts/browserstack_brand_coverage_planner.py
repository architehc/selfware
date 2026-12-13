#!/usr/bin/env python3
"""Continuous BrowserStack Multi-Brand Real-Device Coverage Planner.

Queries the live BrowserStack App Automate devices API
(`GET https://api-cloud.browserstack.com/app-automate/devices.json`) when
credentials are provided, or loads a saved catalog JSON in offline/CI mode.

Classifies every physical device by:
  - OEM Brand (Apple, Samsung, Google, OnePlus, Motorola, Xiaomi, Redmi, Poco,
    Oppo, Vivo, Realme, Nothing, Huawei, Honor, Sony, Asus, Nokia, Lenovo, LG,
    ZTE, Tecno, Infinix, Fairphone, Solana Mobile, etc.)
  - Form Factor (`foldable`, `tablet`, `phone`)
  - OS Version (major/minor/patch + beta flag)

Diffs against all previously verified `browserstack_100apps_visual_e2e/**/summary.json`
receipts and deterministically ranks the Next Priority Brand-Expansion Wave:
  1. Tier 1 (`zero_coverage_oem_brand`): 0-coverage OEM brands first (round-robin
     so every untested OEM brand receives representation before repeats).
  2. Tier 2 (`untested_foldable`): Untested physical foldables (Galaxy Z Fold/Flip,
     Pixel Fold, OnePlus Open, Motorola Razr, Huawei Mate X/Pocket, Xiaomi Mix Fold,
     Oppo Find N, Vivo X Fold, Honor Magic V, etc.).
  3. Tier 3 (`untested_os_floor`): Untested Android/iOS OS major versions within
     supported OS floor bounds (e.g., Android >= 10, iOS >= 16).
  4. Tier 4 (`regression_recheck`): Explicitly flagged regression re-checks (e.g.,
     Samsung Galaxy S26 Android 16 16 KB ELF alignment verification) or prior
     non-passing devices.
  5. Tier 5 (`fleet_depth_expansion`): General untested fleet expansion favoring
     untested form factors, under-represented brands, and high-availability tiers.

Also emits an honest catalog-availability gap audit (AGENTS.md Rule 3) reporting
which target OEM brands and form factors (such as foldables) are absent from the
queried BrowserStack account catalog.

100% Python 3.9+ standard-library only (works cleanly in bare venv and hermetic CI).
"""

from __future__ import annotations

import argparse
import base64
from dataclasses import dataclass, field
import datetime as dt
import json
import os
import pathlib
import re
import sys
import urllib.error
import urllib.parse
import urllib.request
from typing import Any, Dict, Iterable, List, Optional, Sequence, Set, Tuple

SCHEMA_VERSION = "selfware-bs-brand-coverage-plan/1.0"
DEVICES_API_URL = "https://api-cloud.browserstack.com/app-automate/devices.json"

DEFAULT_SUMMARIES_DIR = pathlib.Path(
    "/Users/ivo/.gemini/antigravity-cli/brain/90e50ec0-cd2a-463e-95e5-3560cbc1c639/browserstack_100apps_visual_e2e"
)
DEFAULT_MCP_CONFIG_PATH = pathlib.Path("/Users/ivo/.gemini/config/mcp_config.json")

# Industry OEM brands tracked for honest catalog-availability gap reporting.
TARGET_INDUSTRY_BRANDS: Tuple[str, ...] = (
    "Apple",
    "Samsung",
    "Google",
    "OnePlus",
    "Motorola",
    "Huawei",
    "Xiaomi",
    "Redmi",
    "Oppo",
    "Vivo",
    "Realme",
    "Nothing",
    "Honor",
    "Sony",
    "Asus",
)

# Ordered brand classification rules (more specific sub-brands checked before parent OEMs).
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
    ("Nokia", re.compile(r"\bnokia\b", re.IGNORECASE)),
    ("Lenovo", re.compile(r"\blenovo\b", re.IGNORECASE)),
    ("LG", re.compile(r"\blg\b", re.IGNORECASE)),
    ("ZTE", re.compile(r"\b(?:zte|nubia|redmagic)\b", re.IGNORECASE)),
    ("Tecno", re.compile(r"\btecno\b", re.IGNORECASE)),
    ("Infinix", re.compile(r"\binfinix\b", re.IGNORECASE)),
    ("Fairphone", re.compile(r"\bfairphone\b", re.IGNORECASE)),
    ("Solana Mobile", re.compile(r"\b(?:solana|seeker|saga)\b", re.IGNORECASE)),
)

# Foldable patterns checked BEFORE tablet/phone patterns.
FOLDABLE_PATTERNS: Tuple[re.Pattern[str], ...] = (
    re.compile(r"\bfold\b", re.IGNORECASE),
    re.compile(r"\bflip\b", re.IGNORECASE),
    re.compile(r"\brazr\b", re.IGNORECASE),
    re.compile(r"\bone\s*plus\s+open\b", re.IGNORECASE),
    re.compile(r"\bfind\s+n\d*\b", re.IGNORECASE),
    re.compile(r"\bmate\s+x[st\d]*\b", re.IGNORECASE),
    re.compile(r"\bmagic\s+v[s\d]*\b", re.IGNORECASE),
    re.compile(r"\bpocket\s+[s\d]+\b", re.IGNORECASE),
    re.compile(r"\bsurface\s+duo\b", re.IGNORECASE),
)

# Tablet patterns checked AFTER foldable patterns.
TABLET_PATTERNS: Tuple[re.Pattern[str], ...] = (
    re.compile(r"\bipad\b", re.IGNORECASE),
    re.compile(r"\btab\b", re.IGNORECASE),
    re.compile(r"\btablet\b", re.IGNORECASE),
    re.compile(r"\bmatepad\b", re.IGNORECASE),
    re.compile(r"\b(?:xiaomi|redmi|oppo|vivo|oneplus|honor|lenovo|realme|nokia)\s+pad\b", re.IGNORECASE),
)

OS_VERSION_RE = re.compile(r"^\s*(\d+)(?:\.(\d+))?(?:\.(\d+))?(.*)$")
DEVICE_OS_SUFFIX_RE = re.compile(r"^(.*)-(\d+(?:\.\d+)*(?:\s+[A-Za-z0-9._-]+)?)\s*$")
TIER_NUM_RE = re.compile(r"(\d+)")

PRIORITY_TIER_NAMES: Dict[int, str] = {
    1: "zero_coverage_oem_brand",
    2: "untested_foldable",
    3: "untested_os_floor",
    4: "regression_recheck",
    5: "fleet_depth_expansion",
}


@dataclass(frozen=True)
class OsVersionInfo:
    raw: str
    major: int
    minor: int
    patch: int
    is_beta: bool

    @property
    def major_label(self) -> str:
        return f"{self.major} Beta" if self.is_beta else str(self.major)

    def sort_key(self) -> Tuple[int, int, int, int]:
        # Non-beta sorts ahead of beta for the same major version when reversed if desired;
        # here ascending tuple: (major, minor, patch, 0 if beta else 1).
        return (self.major, self.minor, self.patch, 0 if self.is_beta else 1)


@dataclass(frozen=True)
class CatalogDevice:
    device: str
    platform: str  # "android" | "ios"
    os_version: str
    os_info: OsVersionInfo
    brand: str
    form_factor: str  # "phone" | "foldable" | "tablet"
    real_mobile: bool = True
    device_tier: Optional[str] = None
    device_limit: Optional[int] = None

    @property
    def device_key(self) -> str:
        return f"{self.device}-{self.os_version}"

    @property
    def match_key(self) -> Tuple[str, str, int, bool]:
        return (
            normalize_device_name(self.device),
            self.platform,
            self.os_info.major,
            self.os_info.is_beta,
        )

    @property
    def tier_rank(self) -> int:
        if not self.device_tier:
            return 99
        m = TIER_NUM_RE.search(self.device_tier)
        return int(m.group(1)) if m else 99

    def to_dict(self) -> Dict[str, Any]:
        return {
            "device_key": self.device_key,
            "device": self.device,
            "platform": self.platform,
            "os_version": self.os_version,
            "os_major": self.os_info.major,
            "is_beta": self.os_info.is_beta,
            "brand": self.brand,
            "form_factor": self.form_factor,
            "real_mobile": self.real_mobile,
            "device_tier": self.device_tier,
            "device_limit": self.device_limit,
        }


@dataclass
class TestedDeviceRecord:
    device_key: str
    device: str
    platform: str
    os_version: str
    os_info: OsVersionInfo
    brand: str
    form_factor: str
    status: str
    passed: int
    failed: int
    total_tests: int
    zero_egress_verified: bool
    source_summary: str

    @property
    def is_passing(self) -> bool:
        return self.status == "passed" and self.failed == 0 and self.passed > 0

    @property
    def match_key(self) -> Tuple[str, str, int, bool]:
        return (
            normalize_device_name(self.device),
            self.platform,
            self.os_info.major,
            self.os_info.is_beta,
        )

    def to_dict(self) -> Dict[str, Any]:
        return {
            "device_key": self.device_key,
            "device": self.device,
            "platform": self.platform,
            "os_version": self.os_version,
            "os_major": self.os_info.major,
            "is_beta": self.os_info.is_beta,
            "brand": self.brand,
            "form_factor": self.form_factor,
            "status": self.status,
            "passed": self.passed,
            "failed": self.failed,
            "total_tests": self.total_tests,
            "is_passing": self.is_passing,
            "zero_egress_verified": self.zero_egress_verified,
            "source_summary": self.source_summary,
        }


@dataclass
class PlannedDevice:
    rank: int
    catalog_device: CatalogDevice
    priority_tier: int
    priority_category: str
    reasons: List[str] = field(default_factory=list)
    is_regression_recheck: bool = False
    previously_tested: bool = False

    def to_dict(self) -> Dict[str, Any]:
        d = self.catalog_device.to_dict()
        d.update(
            {
                "rank": self.rank,
                "priority_tier": self.priority_tier,
                "priority_category": self.priority_category,
                "reasons": list(self.reasons),
                "is_regression_recheck": self.is_regression_recheck,
                "previously_tested": self.previously_tested,
            }
        )
        return d


def sanitize_text(text: str, user: str = "", key: str = "") -> str:
    """Redact credentials and basic-auth tokens from error or log strings."""
    if not text:
        return text
    out = text
    if key:
        out = out.replace(key, "[REDACTED_KEY]")
        out = out.replace(urllib.parse.quote(key, safe=""), "[REDACTED_KEY]")
    if user and key:
        b64 = base64.b64encode(f"{user}:{key}".encode("utf-8")).decode("ascii")
        out = out.replace(b64, "[REDACTED_B64]")
    out = re.sub(r"(https?://)([^/@\s]+):([^/@\s]+)@", r"\1[REDACTED]@", out)
    return out


def normalize_device_name(device_name: str) -> str:
    return re.sub(r"\s+", " ", device_name.strip().lower())


def normalize_platform(raw_os: str, device_name: str = "") -> str:
    val = raw_os.strip().lower()
    if val in ("ios", "ipados", "iphone", "ipad"):
        return "ios"
    if val == "android":
        return "android"
    lowered = device_name.lower()
    if "iphone" in lowered or "ipad" in lowered or "ipod" in lowered:
        return "ios"
    return "android"


def parse_os_version(raw_version: str) -> OsVersionInfo:
    s = str(raw_version or "").strip()
    m = OS_VERSION_RE.match(s)
    if not m:
        return OsVersionInfo(
            raw=s,
            major=0,
            minor=0,
            patch=0,
            is_beta=("beta" in s.lower() or "preview" in s.lower()),
        )
    major = int(m.group(1))
    minor = int(m.group(2)) if m.group(2) is not None else 0
    patch = int(m.group(3)) if m.group(3) is not None else 0
    tail = (m.group(4) or "").lower()
    is_beta = any(tok in tail for tok in ("beta", "preview", "rc", "alpha", "dev"))
    return OsVersionInfo(raw=s, major=major, minor=minor, patch=patch, is_beta=is_beta)


def classify_brand(device_name: str, platform: str = "") -> str:
    """Deterministically classify a real device display name into an OEM brand."""
    cleaned = device_name.strip()
    if not cleaned:
        return "Apple" if normalize_platform(platform) == "ios" else "Unknown"
    for brand, pattern in BRAND_RULES:
        if pattern.search(cleaned):
            return brand
    if normalize_platform(platform, cleaned) == "ios":
        return "Apple"
    first_token = cleaned.split()[0]
    return first_token if first_token else "Unknown"


def classify_form_factor(device_name: str, platform: str = "") -> str:
    """Classify a device into `foldable`, `tablet`, or `phone`."""
    cleaned = device_name.strip()
    for pat in FOLDABLE_PATTERNS:
        if pat.search(cleaned):
            return "foldable"
    for pat in TABLET_PATTERNS:
        if pat.search(cleaned):
            return "tablet"
    return "phone"


def split_device_and_os(
    device_key: str, info: Optional[Dict[str, Any]] = None
) -> Tuple[str, str]:
    """Split a receipt key or device string like `Samsung Galaxy S26-16.0` into (device, os_version)."""
    info = info or {}
    raw_name = str(info.get("device") or device_key).strip()
    os_version = str(info.get("os_version") or "").strip()
    if not os_version:
        m = DEVICE_OS_SUFFIX_RE.match(raw_name)
        if m:
            raw_name = m.group(1).strip()
            os_version = m.group(2).strip()
    else:
        suffix = f"-{os_version}"
        if raw_name.endswith(suffix):
            raw_name = raw_name[: -len(suffix)].strip()
        else:
            # Handle case where raw_name has "-16.0" while os_version is "16" or vice versa
            m = DEVICE_OS_SUFFIX_RE.match(raw_name)
            if m and parse_os_version(m.group(2)).major == parse_os_version(os_version).major:
                raw_name = m.group(1).strip()
    return raw_name, os_version


def discover_credentials(
    username: str = "",
    access_key: str = "",
    mcp_config_path: Optional[pathlib.Path] = None,
) -> Optional[Tuple[str, str]]:
    """Resolve BrowserStack credentials from CLI args, env vars, or optional MCP config."""
    u = (
        username.strip()
        or os.environ.get("BS_USER", "").strip()
        or os.environ.get("BROWSERSTACK_USERNAME", "").strip()
    )
    k = (
        access_key.strip()
        or os.environ.get("BS_KEY", "").strip()
        or os.environ.get("BROWSERSTACK_ACCESS_KEY", "").strip()
    )
    if u and k:
        return u, k
    if mcp_config_path and mcp_config_path.is_file():
        try:
            cfg = json.loads(mcp_config_path.read_text(encoding="utf-8"))
            env = cfg.get("mcpServers", {}).get("browserstack", {}).get("env", {})
            u2 = str(env.get("BROWSERSTACK_USERNAME") or "").strip()
            k2 = str(env.get("BROWSERSTACK_ACCESS_KEY") or "").strip()
            if u2 and k2:
                return u2, k2
        except (OSError, ValueError, TypeError):
            return None
    return None


def fetch_live_catalog(
    username: str,
    access_key: str,
    *,
    api_url: str = DEVICES_API_URL,
    timeout_sec: int = 30,
) -> List[Dict[str, Any]]:
    """Fetch BrowserStack App Automate real-device catalog using stdlib urllib."""
    token = base64.b64encode(f"{username}:{access_key}".encode("utf-8")).decode("ascii")
    req = urllib.request.Request(
        api_url,
        headers={
            "Authorization": f"Basic {token}",
            "Accept": "application/json",
            "User-Agent": "selfware-brand-coverage-planner/1.0",
        },
        method="GET",
    )
    try:
        with urllib.request.urlopen(req, timeout=timeout_sec) as resp:
            raw = resp.read().decode("utf-8")
    except urllib.error.URLError as exc:
        raise RuntimeError(
            f"Failed to query BrowserStack devices API: {sanitize_text(str(exc), username, access_key)}"
        ) from None
    data = json.loads(raw)
    if not isinstance(data, list):
        raise ValueError(f"Expected JSON array from devices API, got {type(data).__name__}")
    return data


def load_catalog_file(path: pathlib.Path) -> List[Dict[str, Any]]:
    raw = json.loads(path.read_text(encoding="utf-8"))
    if isinstance(raw, list):
        return raw
    if isinstance(raw, dict) and isinstance(raw.get("devices"), list):
        return raw["devices"]
    raise ValueError(f"Unsupported catalog JSON format in {path}")


def parse_catalog(
    raw_entries: Sequence[Dict[str, Any]],
    *,
    real_only: bool = True,
    platform_filter: str = "all",
    exclude_zero_limit: bool = False,
) -> List[CatalogDevice]:
    """Parse and deduplicate BrowserStack catalog entries into classified CatalogDevice objects."""
    seen: Set[Tuple[str, str, str]] = set()
    devices: List[CatalogDevice] = []
    pf = platform_filter.strip().lower()

    for entry in raw_entries:
        if not isinstance(entry, dict):
            continue
        real_mobile = bool(entry.get("realMobile", True))
        if real_only and not real_mobile:
            continue
        dev_name = str(entry.get("device") or "").strip()
        os_ver = str(entry.get("os_version") or "").strip()
        if not dev_name or not os_ver:
            continue
        platform = normalize_platform(str(entry.get("os") or entry.get("platform") or ""), dev_name)
        if pf != "all" and platform != pf:
            continue

        raw_limit = entry.get("device_limit")
        device_limit: Optional[int] = (
            int(raw_limit)
            if isinstance(raw_limit, int) and not isinstance(raw_limit, bool)
            else None
        )
        if exclude_zero_limit and device_limit == 0:
            continue

        dedup_key = (normalize_device_name(dev_name), platform, os_ver.lower())
        if dedup_key in seen:
            continue
        seen.add(dedup_key)

        os_info = parse_os_version(os_ver)
        brand = classify_brand(dev_name, platform)
        form_factor = classify_form_factor(dev_name, platform)
        tier = str(entry.get("device_tier") or "").strip() or None

        devices.append(
            CatalogDevice(
                device=dev_name,
                platform=platform,
                os_version=os_ver,
                os_info=os_info,
                brand=brand,
                form_factor=form_factor,
                real_mobile=real_mobile,
                device_tier=tier,
                device_limit=device_limit,
            )
        )

    devices.sort(
        key=lambda d: (
            d.platform,
            d.brand.lower(),
            d.device.lower(),
            -d.os_info.major,
            d.os_version.lower(),
        )
    )
    return devices


def _extract_counts_from_receipt(info: Dict[str, Any]) -> Tuple[int, int, int]:
    passed = info.get("passed")
    failed = info.get("failed")
    total = info.get("total_tests")
    if isinstance(passed, int) and isinstance(total, int):
        f_cnt = int(failed) if isinstance(failed, int) else max(total - passed, 0)
        return passed, f_cnt, total

    tstatus = info.get("testcases_status")
    if isinstance(tstatus, dict):
        p_cnt = int(tstatus.get("passed", 0) or 0)
        f_cnt = (
            int(tstatus.get("failed", 0) or 0)
            + int(tstatus.get("error", 0) or 0)
            + int(tstatus.get("timedout", 0) or 0)
        )
        s_cnt = int(tstatus.get("skipped", 0) or 0)
        return p_cnt, f_cnt, p_cnt + f_cnt + s_cnt

    tcases = info.get("testcases")
    if isinstance(tcases, list):
        p_cnt = sum(
            1 for tc in tcases if isinstance(tc, dict) and str(tc.get("status", "")).lower() == "passed"
        )
        f_cnt = sum(
            1
            for tc in tcases
            if isinstance(tc, dict)
            and str(tc.get("status", "")).lower() in ("failed", "error", "timedout")
        )
        return p_cnt, f_cnt, len(tcases)

    return 0, 0, 0


def _extract_zero_egress(info: Dict[str, Any]) -> bool:
    if info.get("zero_egress_verified") is True:
        return True
    metrics = info.get("metrics")
    if isinstance(metrics, dict):
        if metrics.get("zero_egress_verified") is True and metrics.get("trafficstats_tx_delta_bytes") == 0:
            return True
    receipts = info.get("receipts")
    if isinstance(receipts, list) and receipts:
        if all(isinstance(r, dict) and r.get("cloud_egress_bytes") == 0 for r in receipts):
            return True
    for key in ("egress_zero_byte_log_proofs", "sensory_and_egress_log_highlights"):
        lines = info.get(key)
        if isinstance(lines, list):
            for ln in lines:
                if isinstance(ln, str) and ("delta=0 B" in ln or "0 B verified" in ln):
                    return True
    return False


def discover_tested_devices(
    summaries_dir: Optional[pathlib.Path],
) -> Tuple[List[TestedDeviceRecord], List[str]]:
    """Recursively scan `**/summary.json` receipts and return deduplicated tested device records."""
    if summaries_dir is None or not summaries_dir.exists():
        return [], []

    summary_paths = sorted(summaries_dir.rglob("summary.json"))
    loaded_files: List[str] = []
    # Keep best record per match_key (passing takes precedence over failed).
    by_match_key: Dict[Tuple[str, str, int, bool], TestedDeviceRecord] = {}

    for path in summary_paths:
        try:
            data = json.loads(path.read_text(encoding="utf-8"))
        except (OSError, ValueError):
            continue
        if not isinstance(data, dict):
            continue
        raw_devices = data.get("devices")
        if not isinstance(raw_devices, dict):
            continue

        rel_path = str(path.relative_to(summaries_dir))
        loaded_files.append(rel_path)

        for dev_key, info in raw_devices.items():
            if not isinstance(info, dict):
                continue
            dev_name, os_ver = split_device_and_os(dev_key, info)
            platform = normalize_platform(
                str(info.get("platform") or info.get("os") or ""),
                f"{dev_name} {rel_path}",
            )
            os_info = parse_os_version(os_ver)
            brand = classify_brand(dev_name, platform)
            form_factor = classify_form_factor(dev_name, platform)
            status = str(info.get("status", "unknown")).strip().lower()
            passed, failed, total = _extract_counts_from_receipt(info)
            zero_egress = _extract_zero_egress(info)

            rec = TestedDeviceRecord(
                device_key=f"{dev_name}-{os_ver}" if os_ver else dev_name,
                device=dev_name,
                platform=platform,
                os_version=os_ver,
                os_info=os_info,
                brand=brand,
                form_factor=form_factor,
                status=status,
                passed=passed,
                failed=failed,
                total_tests=total,
                zero_egress_verified=zero_egress,
                source_summary=rel_path,
            )

            existing = by_match_key.get(rec.match_key)
            if existing is None or (rec.is_passing and not existing.is_passing) or (
                rec.is_passing and existing.is_passing
            ):
                by_match_key[rec.match_key] = rec

        # Also record harness_compatibility_observations as non-passing if not already passing.
        obs = data.get("harness_compatibility_observations")
        if isinstance(obs, dict):
            for dev_key, info in obs.items():
                if not isinstance(info, dict):
                    continue
                dev_name, os_ver = split_device_and_os(dev_key, info)
                platform = normalize_platform(str(info.get("platform") or ""), dev_name)
                os_info = parse_os_version(os_ver)
                rec = TestedDeviceRecord(
                    device_key=f"{dev_name}-{os_ver}" if os_ver else dev_name,
                    device=dev_name,
                    platform=platform,
                    os_version=os_ver,
                    os_info=os_info,
                    brand=classify_brand(dev_name, platform),
                    form_factor=classify_form_factor(dev_name, platform),
                    status=str(info.get("status", "failed")).strip().lower(),
                    passed=0,
                    failed=1,
                    total_tests=1,
                    zero_egress_verified=False,
                    source_summary=rel_path,
                )
                if rec.match_key not in by_match_key:
                    by_match_key[rec.match_key] = rec

    records = sorted(
        by_match_key.values(),
        key=lambda r: (r.platform, r.brand.lower(), r.device.lower(), r.os_info.major),
    )
    return records, loaded_files


def _parse_recheck_specs(rechecks: Sequence[str]) -> Set[Tuple[str, Optional[int]]]:
    specs: Set[Tuple[str, Optional[int]]] = set()
    for raw in rechecks:
        s = raw.strip()
        if not s:
            continue
        dev_name, os_ver = split_device_and_os(s)
        os_major = parse_os_version(os_ver).major if os_ver else None
        specs.add((normalize_device_name(dev_name), os_major))
    return specs


def _matches_recheck(dev: CatalogDevice, specs: Set[Tuple[str, Optional[int]]]) -> bool:
    norm = normalize_device_name(dev.device)
    return (norm, dev.os_info.major) in specs or (norm, None) in specs


def _is_eligible_os(
    dev: CatalogDevice,
    *,
    min_android_os: int,
    min_ios_os: int,
    include_beta: bool,
) -> bool:
    if dev.os_info.is_beta and not include_beta:
        return False
    if dev.platform == "android":
        return dev.os_info.major >= min_android_os
    if dev.platform == "ios":
        return dev.os_info.major >= min_ios_os
    return True


def _representative_sort_key(
    dev: CatalogDevice,
    *,
    tested_brand_counts: Dict[str, int],
    tested_form_factors: Set[str],
    prefer_oldest_os: bool = False,
) -> Tuple[Any, ...]:
    """Deterministic preference order when picking among candidates inside the same tier."""
    # Prefer stable over beta, foldable > tablet > phone when diversifying,
    # higher device_limit (>0 before 0), lower BrowserStack tier number (Tier 1 best),
    # fewer already-tested devices for that brand, newer OS (unless hunting floor),
    # then deterministic name tie-break.
    beta_pen = 1 if dev.os_info.is_beta else 0
    zero_limit_pen = 1 if dev.device_limit == 0 else 0
    ff_rank = {"foldable": 0, "tablet": 1, "phone": 2}.get(dev.form_factor, 3)
    untested_ff_bonus = 0 if dev.form_factor not in tested_form_factors else 1
    os_rank = dev.os_info.major if prefer_oldest_os else -dev.os_info.major
    brand_count = tested_brand_counts.get(dev.brand, 0)
    limit_rank = -(dev.device_limit if dev.device_limit is not None else -1)
    return (
        beta_pen,
        untested_ff_bonus,
        brand_count,
        ff_rank,
        zero_limit_pen,
        os_rank,
        dev.tier_rank,
        limit_rank,
        dev.brand.lower(),
        dev.device.lower(),
        dev.os_version.lower(),
    )


def build_coverage_plan(
    catalog: Sequence[CatalogDevice],
    tested_records: Sequence[TestedDeviceRecord],
    *,
    wave_size: int = 8,
    batch_size: int = 2,
    regression_rechecks: Sequence[str] = (),
    min_android_os: int = 10,
    min_ios_os: int = 16,
    include_beta: bool = True,
    summaries_loaded: Sequence[str] = (),
    catalog_source: str = "offline_json",
    platform_filter: str = "all",
) -> Dict[str, Any]:
    """Compute brand/form-factor/OS coverage diff and deterministic Next Priority Wave."""
    pf = platform_filter.strip().lower()
    scoped_tested = (
        [r for r in tested_records if r.platform == pf]
        if pf in ("android", "ios")
        else list(tested_records)
    )
    passing_records = [r for r in scoped_tested if r.is_passing]
    failing_records = [r for r in scoped_tested if not r.is_passing]

    passing_keys: Set[Tuple[str, str, int, bool]] = {r.match_key for r in passing_records}
    failing_keys: Set[Tuple[str, str, int, bool]] = {r.match_key for r in failing_records}

    tested_brand_counts: Dict[str, int] = {}
    tested_form_factors: Set[str] = set()
    tested_os_majors: Dict[str, Set[Tuple[int, bool]]] = {"android": set(), "ios": set()}

    for rec in passing_records:
        tested_brand_counts[rec.brand] = tested_brand_counts.get(rec.brand, 0) + 1
        tested_form_factors.add(rec.form_factor)
        tested_os_majors.setdefault(rec.platform, set()).add(
            (rec.os_info.major, rec.os_info.is_beta)
        )

    covered_brands: Set[str] = set(tested_brand_counts.keys())
    recheck_specs = _parse_recheck_specs(regression_rechecks)

    eligible_catalog: List[CatalogDevice] = []
    excluded_below_os_floor: List[CatalogDevice] = []
    for dev in catalog:
        if _is_eligible_os(
            dev,
            min_android_os=min_android_os,
            min_ios_os=min_ios_os,
            include_beta=include_beta,
        ):
            eligible_catalog.append(dev)
        else:
            excluded_below_os_floor.append(dev)

    # Catalog brand and form-factor inventory (honest availability audit)
    catalog_brands: Set[str] = {d.brand for d in catalog}
    eligible_brands: Set[str] = {d.brand for d in eligible_catalog}
    catalog_foldables = [d for d in catalog if d.form_factor == "foldable"]
    catalog_tablets = [d for d in catalog if d.form_factor == "tablet"]
    catalog_phones = [d for d in catalog if d.form_factor == "phone"]

    zero_coverage_brands_in_catalog = sorted(eligible_brands - covered_brands)
    if pf == "android":
        target_brands_for_platform = tuple(b for b in TARGET_INDUSTRY_BRANDS if b != "Apple")
    elif pf == "ios":
        target_brands_for_platform = ("Apple",)
    else:
        target_brands_for_platform = TARGET_INDUSTRY_BRANDS
    absent_target_brands = [
        b for b in target_brands_for_platform if b not in catalog_brands
    ]

    # Partition eligible catalog into untested vs previously passing
    untested_eligible = [d for d in eligible_catalog if d.match_key not in passing_keys]
    recheck_candidates = [
        d
        for d in eligible_catalog
        if _matches_recheck(d, recheck_specs) or d.match_key in failing_keys
    ]

    # Build deterministic priority wave:
    # Tier 1: 0-coverage OEM brands (round-robin 1 representative per brand first)
    # Tier 2: Untested physical foldables
    # Tier 3: Untested OS major versions (1 representative per untested (platform, os_major, is_beta) first)
    # Tier 4: Regression re-checks (explicit --recheck or previously failing devices)
    # Tier 5: Fleet depth expansion (remaining untested eligible devices, favoring untested form factors & under-represented brands)
    selected: List[PlannedDevice] = []
    selected_keys: Set[Tuple[str, str, int, bool]] = set()

    def _add_candidate(
        dev: CatalogDevice,
        tier: int,
        reasons: List[str],
        *,
        is_recheck: bool = False,
    ) -> bool:
        if len(selected) >= wave_size or dev.match_key in selected_keys:
            return False
        selected_keys.add(dev.match_key)
        selected.append(
            PlannedDevice(
                rank=len(selected) + 1,
                catalog_device=dev,
                priority_tier=tier,
                priority_category=PRIORITY_TIER_NAMES[tier],
                reasons=reasons,
                is_regression_recheck=is_recheck,
                previously_tested=(dev.match_key in passing_keys),
            )
        )
        return True

    # --- Tier 1: 0-coverage OEM brands (round-robin per brand) ---
    by_zero_brand: Dict[str, List[CatalogDevice]] = {}
    for dev in untested_eligible:
        if dev.brand not in covered_brands:
            by_zero_brand.setdefault(dev.brand, []).append(dev)
    for brand in sorted(by_zero_brand.keys()):
        by_zero_brand[brand].sort(
            key=lambda d: _representative_sort_key(
                d,
                tested_brand_counts=tested_brand_counts,
                tested_form_factors=tested_form_factors,
            )
        )
    # Pick 1 representative from every 0-coverage brand first!
    for brand in sorted(by_zero_brand.keys()):
        if len(selected) >= wave_size:
            break
        dev = by_zero_brand[brand][0]
        reasons = [f"0-coverage OEM brand ({brand})"]
        if dev.form_factor == "foldable":
            reasons.append("untested physical foldable")
        if (dev.os_info.major, dev.os_info.is_beta) not in tested_os_majors.get(
            dev.platform, set()
        ):
            reasons.append(f"untested {dev.platform} OS {dev.os_info.major_label}")
        if dev.device_limit == 0:
            reasons.append("catalog device_limit=0 (verify live availability)")
        _add_candidate(dev, 1, reasons)

    # --- Tier 2: Untested physical foldables ---
    untested_foldables = [
        d
        for d in untested_eligible
        if d.form_factor == "foldable" and d.match_key not in selected_keys
    ]
    untested_foldables.sort(
        key=lambda d: _representative_sort_key(
            d,
            tested_brand_counts=tested_brand_counts,
            tested_form_factors=tested_form_factors,
        )
    )
    # Round-robin across foldable brands first so Samsung Fold + Pixel Fold + OnePlus Open all rank early
    fold_by_brand: Dict[str, List[CatalogDevice]] = {}
    for d in untested_foldables:
        fold_by_brand.setdefault(d.brand, []).append(d)
    while len(selected) < wave_size and any(fold_by_brand.values()):
        for brand in sorted(fold_by_brand.keys()):
            if not fold_by_brand[brand] or len(selected) >= wave_size:
                continue
            dev = fold_by_brand[brand].pop(0)
            reasons = [f"untested physical foldable ({dev.brand})"]
            if (dev.os_info.major, dev.os_info.is_beta) not in tested_os_majors.get(
                dev.platform, set()
            ):
                reasons.append(f"untested {dev.platform} OS {dev.os_info.major_label}")
            _add_candidate(dev, 2, reasons)

    # --- Tier 3: Untested OS floors/ceilings (1 representative per untested (platform, os_major, is_beta)) ---
    already_planned_os: Dict[str, Set[Tuple[int, bool]]] = {
        "android": set(tested_os_majors.get("android", set())),
        "ios": set(tested_os_majors.get("ios", set())),
    }
    for p in selected:
        cd = p.catalog_device
        already_planned_os.setdefault(cd.platform, set()).add(
            (cd.os_info.major, cd.os_info.is_beta)
        )

    untested_os_buckets: Dict[Tuple[str, int, bool], List[CatalogDevice]] = {}
    for dev in untested_eligible:
        if dev.match_key in selected_keys:
            continue
        os_key = (dev.os_info.major, dev.os_info.is_beta)
        if os_key not in already_planned_os.get(dev.platform, set()):
            untested_os_buckets.setdefault((dev.platform, dev.os_info.major, dev.os_info.is_beta), []).append(dev)

    # Order untested OS buckets: non-beta first, then extremes (lowest floor and highest ceiling), deterministic
    def _os_bucket_order(item: Tuple[str, int, bool]) -> Tuple[int, str, int]:
        plat, major, is_beta = item
        return (1 if is_beta else 0, plat, major)

    for bucket_key in sorted(untested_os_buckets.keys(), key=_os_bucket_order):
        if len(selected) >= wave_size:
            break
        candidates = untested_os_buckets[bucket_key]
        candidates.sort(
            key=lambda d: _representative_sort_key(
                d,
                tested_brand_counts=tested_brand_counts,
                tested_form_factors=tested_form_factors,
            )
        )
        dev = candidates[0]
        plat, major, is_beta = bucket_key
        label = f"{major} Beta" if is_beta else str(major)
        reasons = [f"untested {plat} OS version ({label})"]
        if dev.form_factor == "tablet":
            reasons.append("tablet large-screen layout coverage")
        _add_candidate(dev, 3, reasons)

    # --- Tier 4: Regression re-checks (explicit --recheck or previously failing) ---
    recheck_candidates.sort(
        key=lambda d: (
            0 if _matches_recheck(d, recheck_specs) else 1,
            d.platform,
            d.brand.lower(),
            d.device.lower(),
            -d.os_info.major,
        )
    )
    for dev in recheck_candidates:
        if len(selected) >= wave_size:
            break
        reasons = []
        if _matches_recheck(dev, recheck_specs):
            reasons.append("explicit regression re-check (e.g. 16 KB ELF / layout fix)")
        if dev.match_key in failing_keys:
            reasons.append("previous run non-passing / harness re-check")
        _add_candidate(dev, 4, reasons, is_recheck=True)

    # --- Tier 5: Fleet depth expansion (diversity across brands, form factors, and OS versions) ---
    remaining = [d for d in untested_eligible if d.match_key not in selected_keys]
    planned_brand_counts = dict(tested_brand_counts)
    planned_form_factors = set(tested_form_factors)
    for p in selected:
        planned_brand_counts[p.catalog_device.brand] = (
            planned_brand_counts.get(p.catalog_device.brand, 0) + 1
        )
        planned_form_factors.add(p.catalog_device.form_factor)

    while len(selected) < wave_size and remaining:
        remaining.sort(
            key=lambda d: _representative_sort_key(
                d,
                tested_brand_counts=planned_brand_counts,
                tested_form_factors=planned_form_factors,
            )
        )
        dev = remaining.pop(0)
        reasons = [
            f"untested {dev.brand} {dev.form_factor} ({dev.platform} {dev.os_version})"
        ]
        if dev.form_factor == "tablet":
            reasons.append("large-screen tablet layout depth")
        if _add_candidate(dev, 5, reasons):
            planned_brand_counts[dev.brand] = planned_brand_counts.get(dev.brand, 0) + 1
            planned_form_factors.add(dev.form_factor)

    # Group next wave into parallel execution batches respecting platform homogeneity per batch
    batches: List[Dict[str, Any]] = []
    if batch_size < 1:
        batch_size = 1
    for plat in ("android", "ios"):
        plat_items = [p for p in selected if p.catalog_device.platform == plat]
        for idx in range(0, len(plat_items), batch_size):
            chunk = plat_items[idx : idx + batch_size]
            batches.append(
                {
                    "batch_index": len(batches) + 1,
                    "platform": plat,
                    "devices": [p.catalog_device.device_key for p in chunk],
                    "brands": sorted({p.catalog_device.brand for p in chunk}),
                    "priority_tiers": [p.priority_tier for p in chunk],
                }
            )

    # Build per-brand matrix covering every catalog brand + tested brand + tracked industry brand
    all_matrix_brands = sorted(
        catalog_brands | covered_brands | set(target_brands_for_platform),
        key=lambda b: (
            0 if b in zero_coverage_brands_in_catalog else (1 if b in covered_brands else 2),
            b.lower(),
        ),
    )
    brand_matrix: List[Dict[str, Any]] = []
    for brand in all_matrix_brands:
        cat_devs = [d for d in catalog if d.brand == brand]
        elig_devs = [d for d in eligible_catalog if d.brand == brand]
        pass_devs = [r for r in passing_records if r.brand == brand]
        untested_elig = [d for d in elig_devs if d.match_key not in passing_keys]
        if not cat_devs:
            cov_status = "absent_from_catalog"
        elif pass_devs:
            cov_status = "covered"
        else:
            cov_status = "zero_coverage"
        brand_matrix.append(
            {
                "brand": brand,
                "coverage_status": cov_status,
                "catalog_devices": len(cat_devs),
                "eligible_catalog_devices": len(elig_devs),
                "tested_passing_devices": len(pass_devs),
                "untested_eligible_devices": len(untested_elig),
                "form_factors_in_catalog": sorted({d.form_factor for d in cat_devs}),
                "form_factors_tested": sorted({r.form_factor for r in pass_devs}),
                "os_versions_in_catalog": sorted(
                    {d.os_version for d in cat_devs},
                    key=lambda v: parse_os_version(v).sort_key(),
                ),
                "os_versions_tested": sorted(
                    {r.os_version for r in pass_devs},
                    key=lambda v: parse_os_version(v).sort_key(),
                ),
            }
        )

    covered_catalog_brands = sorted(catalog_brands & covered_brands)
    catalog_brand_cov_pct = (
        round(100.0 * len(covered_catalog_brands) / len(catalog_brands), 1)
        if catalog_brands
        else 0.0
    )

    honest_catalog_gaps: List[str] = []
    if absent_target_brands:
        honest_catalog_gaps.append(
            f"{len(absent_target_brands)} target OEM brands absent from live BrowserStack catalog: {', '.join(absent_target_brands)}"
        )
    if not catalog_foldables:
        honest_catalog_gaps.append(
            "0 physical foldable devices (Galaxy Z Fold/Flip, Pixel Fold, OnePlus Open, Razr) provisioned in queried BrowserStack catalog."
        )
    zero_limit_devs = [d.device_key for d in catalog if d.device_limit == 0]
    if zero_limit_devs:
        honest_catalog_gaps.append(
            f"Catalog marks device_limit=0 for: {', '.join(zero_limit_devs)} (live Espresso API availability should be verified before relying on slot quota)."
        )

    return {
        "schema_version": SCHEMA_VERSION,
        "generated_at_utc": dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "catalog_source": catalog_source,
        "summaries_loaded": list(summaries_loaded),
        "constraints": {
            "wave_size": wave_size,
            "batch_size": batch_size,
            "min_android_os": min_android_os,
            "min_ios_os": min_ios_os,
            "include_beta": include_beta,
            "regression_rechecks_requested": list(regression_rechecks),
        },
        "catalog_summary": {
            "total_real_devices": len(catalog),
            "eligible_real_devices": len(eligible_catalog),
            "excluded_below_os_floor": len(excluded_below_os_floor),
            "android_devices": sum(1 for d in catalog if d.platform == "android"),
            "ios_devices": sum(1 for d in catalog if d.platform == "ios"),
            "available_brands": sorted(catalog_brands),
            "available_brands_count": len(catalog_brands),
            "form_factors": {
                "phone": len(catalog_phones),
                "foldable": len(catalog_foldables),
                "tablet": len(catalog_tablets),
            },
            "absent_target_brands": absent_target_brands,
            "honest_catalog_gaps": honest_catalog_gaps,
        },
        "tested_coverage": {
            "passing_devices_count": len(passing_records),
            "non_passing_devices_count": len(failing_records),
            "covered_brands": sorted(covered_brands),
            "covered_brands_count": len(covered_brands),
            "covered_catalog_brands_count": len(covered_catalog_brands),
            "catalog_brand_coverage_pct": catalog_brand_cov_pct,
            "zero_coverage_brands_in_catalog": zero_coverage_brands_in_catalog,
            "covered_form_factors": sorted(tested_form_factors),
            "android_os_majors_covered": sorted(
                {m for m, b in tested_os_majors.get("android", set()) if not b}
            ),
            "ios_os_majors_covered": sorted(
                {m for m, b in tested_os_majors.get("ios", set()) if not b}
            ),
            "passing_devices": [r.to_dict() for r in passing_records],
            "non_passing_devices": [r.to_dict() for r in failing_records],
        },
        "brand_matrix": brand_matrix,
        "next_priority_wave": [p.to_dict() for p in selected],
        "recommended_batches": batches,
    }


def render_markdown_report(plan: Dict[str, Any]) -> str:
    """Render a concise, honest GitHub-flavored Markdown brand-coverage report."""
    cs = plan["catalog_summary"]
    tc = plan["tested_coverage"]
    lines: List[str] = [
        "# BrowserStack Continuous Multi-Brand Real-Device Coverage Plan",
        "",
        f"- **Generated (UTC):** `{plan['generated_at_utc']}`",
        f"- **Catalog Source:** `{plan['catalog_source']}` ({cs['total_real_devices']} real devices: {cs['android_devices']} Android, {cs['ios_devices']} iOS/iPadOS)",
        f"- **Summaries Loaded:** `{len(plan['summaries_loaded'])}` ({', '.join(plan['summaries_loaded']) or 'none'})",
        f"- **Covered OEM Brands:** **{tc['covered_brands_count']}** (`{', '.join(tc['covered_brands']) or 'none'}`)",
        f"- **Live Catalog Brand Coverage:** **{tc['covered_catalog_brands_count']}/{cs['available_brands_count']}** ({tc['catalog_brand_coverage_pct']}%)",
        f"- **0-Coverage Brands in Catalog:** `{', '.join(tc['zero_coverage_brands_in_catalog']) or 'NONE (100% of catalog brands covered!)'}`",
        f"- **Catalog Form Factors:** `phone={cs['form_factors']['phone']}`, `foldable={cs['form_factors']['foldable']}`, `tablet={cs['form_factors']['tablet']}`",
        f"- **Tested Passing Physical Devices:** **{tc['passing_devices_count']}** (Android majors: `{tc['android_os_majors_covered']}`, iOS majors: `{tc['ios_os_majors_covered']}`)",
        "",
        "## Honest Catalog Availability Gaps (Rule 3)",
        "",
    ]
    if cs["honest_catalog_gaps"]:
        for gap in cs["honest_catalog_gaps"]:
            lines.append(f"- {gap}")
    else:
        lines.append("- None — all tracked OEM brands and form factors are present in the catalog.")

    lines.extend(
        [
            "",
            "## Next Priority Brand-Expansion Wave",
            "",
            "| Rank | Device Key | Platform | Brand | Form Factor | Tier | Priority Category | Reasons |",
            "| ---: | --- | --- | --- | --- | ---: | --- | --- |",
        ]
    )
    for item in plan["next_priority_wave"]:
        reasons_str = "; ".join(item["reasons"])
        lines.append(
            f"| {item['rank']} | `{item['device_key']}` | {item['platform']} | {item['brand']} | "
            f"{item['form_factor']} | T{item['priority_tier']} | `{item['priority_category']}` | {reasons_str} |"
        )

    lines.extend(
        [
            "",
            "## Recommended Execution Batches",
            "",
        ]
    )
    for b in plan["recommended_batches"]:
        devs = ", ".join(f"`{d}`" for d in b["devices"])
        lines.append(
            f"- **Batch {b['batch_index']} ({b['platform']}):** {devs} — brands: {', '.join(b['brands'])}"
        )

    lines.extend(
        [
            "",
            "## OEM Brand Coverage Matrix",
            "",
            "| OEM Brand | Status | Catalog | Eligible | Tested Passing | Untested Eligible | Form Factors (Catalog) | OS Versions (Tested) |",
            "| --- | --- | ---: | ---: | ---: | ---: | --- | --- |",
        ]
    )
    for row in plan["brand_matrix"]:
        ffs = ", ".join(row["form_factors_in_catalog"]) or "—"
        os_t = ", ".join(row["os_versions_tested"]) or "—"
        lines.append(
            f"| **{row['brand']}** | `{row['coverage_status']}` | {row['catalog_devices']} | "
            f"{row['eligible_catalog_devices']} | {row['tested_passing_devices']} | "
            f"{row['untested_eligible_devices']} | {ffs} | {os_t} |"
        )

    lines.append("")
    return "\n".join(lines)


def build_arg_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description="Plan the next priority BrowserStack multi-brand real-device test wave."
    )
    parser.add_argument(
        "--catalog-json",
        type=pathlib.Path,
        default=None,
        help="Offline/CI catalog JSON file (skips live BrowserStack API call).",
    )
    parser.add_argument(
        "--save-catalog",
        type=pathlib.Path,
        default=None,
        help="Optional path to snapshot the fetched live catalog JSON.",
    )
    parser.add_argument(
        "--summaries-dir",
        type=pathlib.Path,
        default=DEFAULT_SUMMARIES_DIR,
        help="Root directory containing browserstack_100apps_visual_e2e/**/summary.json receipts.",
    )
    parser.add_argument(
        "--platform",
        choices=["all", "android", "ios"],
        default="all",
        help="Restrict planned catalog devices to a platform (default: all).",
    )
    parser.add_argument(
        "--wave-size",
        type=int,
        default=8,
        help="Maximum number of devices in the next priority wave (default: 8).",
    )
    parser.add_argument(
        "--batch-size",
        type=int,
        default=2,
        help="Parallel devices per BrowserStack execution batch (default: 2).",
    )
    parser.add_argument(
        "--recheck",
        action="append",
        default=[],
        help="Device key to schedule as a regression re-check (repeatable, e.g. 'Samsung Galaxy S26-16.0').",
    )
    parser.add_argument(
        "--min-android-os",
        type=int,
        default=10,
        help="Minimum supported Android OS major version (default: 10 / API 29).",
    )
    parser.add_argument(
        "--min-ios-os",
        type=int,
        default=16,
        help="Minimum supported iOS/iPadOS major version (default: 16).",
    )
    parser.add_argument(
        "--exclude-beta",
        action="store_true",
        help="Exclude Beta/Preview OS versions from eligible wave selection.",
    )
    parser.add_argument(
        "--exclude-zero-limit",
        action="store_true",
        help="Exclude catalog entries whose device_limit == 0.",
    )
    parser.add_argument(
        "--username",
        default="",
        help="BrowserStack username (defaults to BS_USER / BROWSERSTACK_USERNAME env).",
    )
    parser.add_argument(
        "--access-key",
        default="",
        help="BrowserStack access key (defaults to BS_KEY / BROWSERSTACK_ACCESS_KEY env).",
    )
    parser.add_argument(
        "--mcp-config",
        type=pathlib.Path,
        default=DEFAULT_MCP_CONFIG_PATH,
        help="Fallback MCP config path containing BrowserStack credentials when env vars are unset.",
    )
    parser.add_argument(
        "--json-out",
        type=pathlib.Path,
        default=None,
        help="Optional output path for the structured JSON plan.",
    )
    parser.add_argument(
        "--md-out",
        type=pathlib.Path,
        default=None,
        help="Optional output path for the Markdown report.",
    )
    parser.add_argument(
        "--stdout-format",
        choices=["markdown", "json"],
        default="markdown",
        help="Format printed to stdout (default: markdown).",
    )
    return parser


def main(argv: Optional[Sequence[str]] = None) -> int:
    parser = build_arg_parser()
    args = parser.parse_args(argv)

    if args.catalog_json is not None:
        raw_catalog = load_catalog_file(args.catalog_json)
        catalog_source = str(args.catalog_json)
    else:
        creds = discover_credentials(
            username=args.username,
            access_key=args.access_key,
            mcp_config_path=args.mcp_config,
        )
        if creds is None:
            print(
                "Error: No BrowserStack credentials found and --catalog-json was not provided.",
                file=sys.stderr,
            )
            return 2
        user, key = creds
        raw_catalog = fetch_live_catalog(user, key)
        catalog_source = DEVICES_API_URL
        if args.save_catalog is not None:
            args.save_catalog.parent.mkdir(parents=True, exist_ok=True)
            args.save_catalog.write_text(
                json.dumps(raw_catalog, indent=2), encoding="utf-8"
            )

    catalog = parse_catalog(
        raw_catalog,
        real_only=True,
        platform_filter=args.platform,
        exclude_zero_limit=args.exclude_zero_limit,
    )
    tested_records, summaries_loaded = discover_tested_devices(args.summaries_dir)

    plan = build_coverage_plan(
        catalog,
        tested_records,
        wave_size=args.wave_size,
        batch_size=args.batch_size,
        regression_rechecks=args.recheck,
        min_android_os=args.min_android_os,
        min_ios_os=args.min_ios_os,
        include_beta=not args.exclude_beta,
        summaries_loaded=summaries_loaded,
        catalog_source=catalog_source,
        platform_filter=args.platform,
    )

    md_text = render_markdown_report(plan)
    json_text = json.dumps(plan, indent=2)

    if args.json_out is not None:
        args.json_out.parent.mkdir(parents=True, exist_ok=True)
        args.json_out.write_text(json_text + "\n", encoding="utf-8")
    if args.md_out is not None:
        args.md_out.parent.mkdir(parents=True, exist_ok=True)
        args.md_out.write_text(md_text, encoding="utf-8")

    if args.stdout_format == "json":
        print(json_text)
    else:
        print(md_text)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
