#!/usr/bin/env python3
"""BrowserStack Adaptive Mobile Use-Case Tester Gym & Empirical Turnaround Model.

Implements Milestone M4 (Features F10 + F11):
  1. Strict 5-value provenance enum (`PROVENANCE_ENUM`) normalizing
     `CONSERVATIVE_SPEC_BOUNDED -> ARCHITECTURE_SPEC_BOUNDED`.
  2. Canonical Device Registry & Reconciliation reconciling
     `sovereign_device_gym.DEVICE_PROFILES_12`,
     `benchmarks/mobile/device_gym_sim2real_calibration.json`, and
     `browserstack_brand_coverage_planner` strictly by canonical
     `device_key` / `profile_id` + normalized `(device, platform, os_major)`
     `match_key` — never blindly joining by `dg1..dg8` short IDs.
  3. Hardened BrowserStack log parser & empirical turnaround analyzer
     (`analyze_turnaround`) across real `session_detail.json`,
     `wave9_video_session_detail.json`, `session.json`, and `summary.json` logs:
       - Handles absent `end_time`, dual UTC/`+0000`/ISO/epoch timestamps,
         string vs float `tc["duration"]`, multi-dot `'1.012.78'` durations,
         and `-1.0s` iOS boot clock skew clamping.
       - Quantifies `alloc_s`, `boot_s`, `exec_s`, `inter_tc_gap_s`,
         `post_tc_teardown_s`, `duration_s`, `wall_s`, 2-device batch turnaround,
         `video_clipping_anomaly` (`509s` -> `6.17s` vs `<=120s` intact HD runs),
         and live-measured `SovereignDeviceGym` Sim2Real speedup multiplier.
  4. Adaptive Device-Pair Scheduler & `2-4` TC Session Packer (`plan_adaptive_wave`):
       - Hard-clamps `MAX_CONCURRENT_SESSIONS = 2` and keeps batches
         platform-homogeneous (`android` with `android`, `ios` with `ios`).
       - Pre-filters scenarios locally in `SovereignDeviceGym`.
       - Ranks `(device_key, scenario)` pairs by information gain (Sim2Real
         gap/surprise, `browserstack_brand_coverage_planner` priority,
         Wave 9 visual & fault/detent risk, UX Theory pillar coverage).
       - Packs `2-4` targeted TCs per session targeting `<= 120.0s` predicted
         session duration (`1`-TC fallback only when a single TC > `60.0s`).
  5. Receipt Evaluator & Lean-Exact `ENL1` 6-Gate Trace Router (`score_receipt`):
       - Verifies `0 B` egress (`TrafficStats == 0`, `ambient_egress_bytes == 0`,
         `cloud_egress_bytes == 0`), Wave 9 visual invariants, latency vs
         calibrated Sim2Real band, and UX Theory score (`ux_theory_scorer` if
         available, deterministic stdlib fallback otherwise).
       - Enforces exact `formal/DatasetEnrichmentSoundness.lean` `ENL1` routing:
         `!pii_scrubbed || !zero_leak_ok -> "rejected_discard"`; all 6 True ->
         `"positive_sft_pool"`; else -> `"negative_dpo_quarantine"`.

100% Python 3.9+ standard-library-only (hermetic bare `--without-pip` venv safe).
Zero credential logging, printing, or committing; in-memory credential loading
only, with `sanitize_text` redaction on every error, log, and artifact.
"""

from __future__ import annotations

import argparse
import base64
from dataclasses import asdict, dataclass, field, replace
from datetime import datetime, timedelta, timezone
import hashlib
import importlib.util
import json
import math
import os
import pathlib
import re
import statistics
import sys
import time
from typing import Any, Callable, Dict, FrozenSet, Iterable, List, Mapping, Optional, Sequence, Set, Tuple
import urllib.error
import urllib.parse
import urllib.request

SCRIPT_DIR = pathlib.Path(__file__).resolve().parent
REPO_ROOT = SCRIPT_DIR.parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

import browserstack_brand_coverage_planner as bcp  # noqa: E402
import functiongemma_capability_extensions as fgext  # noqa: E402
import run_browserstack_realworld_conditions as bsrw  # noqa: E402
import run_browserstack_wave7_apps_and_styles_visual as bsw7  # noqa: E402
import run_browserstack_wave9_visual_craft as bsw9  # noqa: E402
import sovereign_device_gym as sdg  # noqa: E402

SCHEMA_VERSION = "selfware-bs-adaptive-usecase-gym/1.0"
TURNAROUND_MODEL_SCHEMA_VERSION = "selfware-bs-adaptive-turnaround-model/1.0"

MAX_CONCURRENT_SESSIONS: int = 2
MAX_SESSION_DURATION_S: float = 120.0
MIN_TCS_PER_SESSION: int = 2
MAX_TCS_PER_SESSION: int = 4
SINGLE_TC_FALLBACK_THRESHOLD_S: float = 60.0

DEFAULT_ARTIFACT_ROOT = pathlib.Path(
    "/Users/ivo/.gemini/antigravity-cli/brain/90e50ec0-cd2a-463e-95e5-3560cbc1c639"
)
DEFAULT_SUMMARIES_DIR = DEFAULT_ARTIFACT_ROOT / "browserstack_100apps_visual_e2e"
DEFAULT_CALIBRATION_PATH = REPO_ROOT / "benchmarks" / "mobile" / "device_gym_sim2real_calibration.json"
DEFAULT_TURNAROUND_MODEL_PATH = REPO_ROOT / "benchmarks" / "mobile" / "browserstack_adaptive_turnaround_model.json"
DEFAULT_NOVEL_BENCH_PATH = SCRIPT_DIR / "benchmarks" / "bench_substrate_novel_usecases_48.jsonl"
DEFAULT_UX_BENCH_PATH = SCRIPT_DIR / "benchmarks" / "bench_ux_theory_48.jsonl"
DEFAULT_UX_SCORER_PATH = SCRIPT_DIR / "ux_theory_scorer.py"

PROVENANCE_ENUM: Tuple[str, ...] = (
    "MEASURED_PHYSICAL_BROWSERSTACK",
    "MEASURED_LOCAL_CPU",
    "CALIBRATED_SIM2REAL",
    "ARCHITECTURE_SPEC_BOUNDED",
    "QUARANTINED",
)
PROVENANCE_SET: FrozenSet[str] = frozenset(PROVENANCE_ENUM)
PROVENANCE_ALIASES: Dict[str, str] = {
    "CONSERVATIVE_SPEC_BOUNDED": "ARCHITECTURE_SPEC_BOUNDED",
    "ARCHITECTURE_SPEC_BOUNDED": "ARCHITECTURE_SPEC_BOUNDED",
    "MEASURED_PHYSICAL_BROWSERSTACK": "MEASURED_PHYSICAL_BROWSERSTACK",
    "MEASURED_LOCAL_CPU": "MEASURED_LOCAL_CPU",
    "CALIBRATED_SIM2REAL": "CALIBRATED_SIM2REAL",
    "QUARANTINED": "QUARANTINED",
}

UX_THEORY_PILLARS: Tuple[str, ...] = (
    "smart_leverage_context",
    "smart_maxim_of_quantity",
    "smart_give_users_credit",
    "smart_progressive_disclosure",
    "forgiving_messy_inputs",
    "forgiving_never_blame",
    "forgiving_rapid_reprompts_assumptions",
    "forgiving_easy_exits_reversals",
)
UX_THEORY_PILLARS_SET: FrozenSet[str] = frozenset(UX_THEORY_PILLARS)

ENL1_BUCKETS: Tuple[str, ...] = (
    "positive_sft_pool",
    "negative_dpo_quarantine",
    "rejected_discard",
)

CORE_RUN_DIRS: Tuple[str, ...] = (
    "browserstack_real_device_benchmarks",
    "browserstack_qwen4_moe_offload",
    "browserstack_wave9_visual_craft",
)
EXTRA_REPORTED_RUN_SUBDIRS: Tuple[str, ...] = (
    "wave8_fresh_oems",
    "wave7_realworld_conditions_android",
    "wave7_realworld_conditions_ios",
)

# Canonical device_key / profile_id -> SovereignDeviceGym short_id bridge.
# Never blindly join by calibration `device_group` dgN because dg1..dg8 diverge
# between `sovereign_device_gym.py` and `device_gym_sim2real_calibration.json`.
CANONICAL_DEVICE_BRIDGE: Dict[str, Dict[str, str]] = {
    "bs_ios_iphone_15_a16": {
        "canonical_device_key": "iPhone 15-17",
        "calibration_group": "dg2_ios_mid_iphone",
        "gym_short_id": "dg1",
        "gym_group_id": "dg1_ios_floor_tablet",
    },
    "bs_ios_iphone_16e_a18": {
        "canonical_device_key": "iPhone 16e-18",
        "calibration_group": "dg3_ios_flagship_sme2",
        "gym_short_id": "dg2",
        "gym_group_id": "dg2_ios_mid_iphone",
    },
    "bs_ios_iphone_16_pro_max_a18_pro": {
        "canonical_device_key": "iPhone 16 Pro Max-18",
        "calibration_group": "dg3_ios_flagship_sme2",
        "gym_short_id": "dg3",
        "gym_group_id": "dg3_ios_flagship_sme2",
    },
    "bs_ios_ipad_air_13_2025_m3": {
        "canonical_device_key": "iPad Air 13 2025-18",
        "calibration_group": "dg4_ios_pro_tablet_m5",
        "gym_short_id": "dg4",
        "gym_group_id": "dg4_ios_pro_tablet_m5",
    },
    "bs_android_moto_g71_sd695": {
        "canonical_device_key": "Motorola Moto G71 5G-11.0",
        "calibration_group": "dg6_android_legacy_nongms",
        "gym_short_id": "dg5",
        "gym_group_id": "dg5_android_floor_tablet",
    },
    "bs_android_s25_ultra_sd8_elite": {
        "canonical_device_key": "Samsung Galaxy S25 Ultra-15.0",
        "calibration_group": "dg7_android_flagship_vulkan",
        "gym_short_id": "dg7",
        "gym_group_id": "dg7_android_flagship_vulkan",
    },
    "bs_android_pixel_10_pro_tensor_g5": {
        "canonical_device_key": "Google Pixel 10 Pro-16.0",
        "calibration_group": "dg7_android_flagship_vulkan",
        "gym_short_id": "dg8",
        "gym_group_id": "dg8_android_adreno840_guard",
    },
    "bs_android_tab_s10_plus_dimensity": {
        "canonical_device_key": "Samsung Galaxy Tab S10 Plus-15.0",
        "calibration_group": "dg10_android_mediatek_dimensity",
        "gym_short_id": "dg10",
        "gym_group_id": "dg10_android_mediatek_dimensity",
    },
    "spec_ios_dg1_ipad_9th_a13": {
        "canonical_device_key": "iPad 9th Gen (A13 Floor Spec)",
        "calibration_group": "dg1_ios_floor_tablet",
        "gym_short_id": "dg1",
        "gym_group_id": "dg1_ios_floor_tablet",
    },
    "spec_android_dg5_tab_a9_plus_sd695": {
        "canonical_device_key": "Samsung Galaxy Tab A9 Plus (SD 695 Floor Spec)",
        "calibration_group": "dg5_android_floor_tablet",
        "gym_short_id": "dg5",
        "gym_group_id": "dg5_android_floor_tablet",
    },
    "spec_android_dg8_s26_ultra_adreno840": {
        "canonical_device_key": "Samsung Galaxy S26 Ultra (Adreno 840 Guard Spec)",
        "calibration_group": "dg8_android_adreno840_guard",
        "gym_short_id": "dg8",
        "gym_group_id": "dg8_android_adreno840_guard",
    },
    "spec_android_dg9_solana_seeker_hsm": {
        "canonical_device_key": "Solana Seeker (Seed Vault HSM Spec)",
        "calibration_group": "dg9_android_seeker_hsm",
        "gym_short_id": "dg9",
        "gym_group_id": "dg9_android_seeker_hsm",
    },
}

DEVICE_NAME_ALIASES: Dict[str, str] = {
    "iphone 15": "bs_ios_iphone_15_a16",
    "iphone 15-17": "bs_ios_iphone_15_a16",
    "iphone 16e": "bs_ios_iphone_16e_a18",
    "iphone 16e-18": "bs_ios_iphone_16e_a18",
    "iphone 16e-18.3": "bs_ios_iphone_16e_a18",
    "iphone 16 pro max": "bs_ios_iphone_16_pro_max_a18_pro",
    "iphone 16 pro max-18": "bs_ios_iphone_16_pro_max_a18_pro",
    "ipad air 13 2025": "bs_ios_ipad_air_13_2025_m3",
    "ipad air 13 2025-18": "bs_ios_ipad_air_13_2025_m3",
    "ipad air 13 m3": "bs_ios_ipad_air_13_2025_m3",
    "motorola moto g71 5g": "bs_android_moto_g71_sd695",
    "motorola moto g71 5g-11.0": "bs_android_moto_g71_sd695",
    "moto g71 5g": "bs_android_moto_g71_sd695",
    "moto g71": "bs_android_moto_g71_sd695",
    "samsung galaxy s25 ultra": "bs_android_s25_ultra_sd8_elite",
    "samsung galaxy s25 ultra-15.0": "bs_android_s25_ultra_sd8_elite",
    "galaxy s25 ultra": "bs_android_s25_ultra_sd8_elite",
    "google pixel 10 pro": "bs_android_pixel_10_pro_tensor_g5",
    "google pixel 10 pro-16.0": "bs_android_pixel_10_pro_tensor_g5",
    "pixel 10 pro": "bs_android_pixel_10_pro_tensor_g5",
    "samsung galaxy tab s10 plus": "bs_android_tab_s10_plus_dimensity",
    "samsung galaxy tab s10 plus-15.0": "bs_android_tab_s10_plus_dimensity",
    "samsung galaxy tab s10+": "bs_android_tab_s10_plus_dimensity",
    "galaxy tab s10+": "bs_android_tab_s10_plus_dimensity",
    "ipad 9th gen": "spec_ios_dg1_ipad_9th_a13",
    "ipad 9th gen (a13 floor spec)": "spec_ios_dg1_ipad_9th_a13",
    "galaxy tab a9 plus": "spec_android_dg5_tab_a9_plus_sd695",
    "samsung galaxy tab a9 plus": "spec_android_dg5_tab_a9_plus_sd695",
    "samsung galaxy tab a9 plus (sd 695 floor spec)": "spec_android_dg5_tab_a9_plus_sd695",
    "galaxy s26 ultra": "spec_android_dg8_s26_ultra_adreno840",
    "samsung galaxy s26 ultra": "spec_android_dg8_s26_ultra_adreno840",
    "samsung galaxy s26 ultra (adreno 840 guard spec)": "spec_android_dg8_s26_ultra_adreno840",
    "solana seeker": "spec_android_dg9_solana_seeker_hsm",
    "solana seeker hsm": "spec_android_dg9_solana_seeker_hsm",
    "solana seeker (seed vault hsm spec)": "spec_android_dg9_solana_seeker_hsm",
}

# Known Wave 9 & hardware risk hotspots per canonical device_key/model
DEVICE_HOTSPOTS: Dict[str, Dict[str, Any]] = {
    "iPhone 16e-18": {
        "risk_bonus": 0.28,
        "visual_checks": ("compact_sheet_detent", "wave7_modal_sheet_scroll"),
        "capability_targets": ("airplane_mode_sovereign_proof", "biometric_vault_gate"),
        "note": "Compact 390x844 sheet detent & Wave 7 modal-sheet scroll regression",
    },
    "Google Pixel 10 Pro-16.0": {
        "risk_bonus": 0.26,
        "visual_checks": ("android16_status_bar_overlap", "vulkan_guarded_qtypes"),
        "capability_targets": ("camera_media_injection", "gps_and_network_throttle"),
        "note": "Android 16 status-bar edge-to-edge overlap & guarded Vulkan + LRU offload",
    },
    "Motorola Moto G71 5G-11.0": {
        "risk_bonus": 0.25,
        "visual_checks": ("constrained_ram_floor", "thermal_loop_clamp"),
        "capability_targets": ("airplane_mode_sovereign_proof", "gps_and_network_throttle"),
        "note": "2911 MiB avail floor & RouterOnly / thermal guard verification",
    },
    "iPad Air 13 2025-18": {
        "risk_bonus": 0.22,
        "visual_checks": ("tablet_thumb_capsule", "split_canvas_bento"),
        "capability_targets": ("camera_media_injection", "airplane_mode_sovereign_proof"),
        "note": "iPad15,6 floating thumb capsule overlap & 2-col split canvas",
    },
    "Samsung Galaxy S25 Ultra-15.0": {
        "risk_bonus": 0.24,
        "visual_checks": ("header_chip_crowding", "modal_drag_handle_dark_contrast"),
        "capability_targets": ("biometric_vault_gate", "camera_media_injection"),
        "note": "Narrow header chip crowding (0-1dp) & dark-mode ModalBottomSheet drag-handle contrast",
    },
    "Samsung Galaxy Tab S10 Plus-15.0": {
        "risk_bonus": 0.18,
        "visual_checks": ("tablet_split_canvas", "modal_drag_handle_dark_contrast"),
        "capability_targets": ("gps_and_network_throttle", "airplane_mode_sovereign_proof"),
        "note": "MediaTek Dimensity LRU offload & landscape tablet layout",
    },
}

DEFAULT_PLATFORM_PHASE_MODELS: Dict[str, Dict[str, Any]] = {
    "android": {
        "platform": "android",
        "alloc_p50_s": 26.0,
        "boot_p50_s": 15.0,
        "inter_tc_gap_per_gap_p50_s": 11.5,
        "post_tc_teardown_p50_s": 26.0,
        "provenance": "MEASURED_PHYSICAL_BROWSERSTACK",
    },
    "ios": {
        "platform": "ios",
        "alloc_p50_s": 19.5,
        "boot_p50_s": 8.0,
        "inter_tc_gap_per_gap_p50_s": 3.0,
        "post_tc_teardown_p50_s": 8.0,
        "provenance": "MEASURED_PHYSICAL_BROWSERSTACK",
    },
}

_BS_SECRET_ENV_RE = re.compile(
    r"\b(BS_KEY|BROWSERSTACK_ACCESS_KEY|BS_USER|BROWSERSTACK_USERNAME|PERCY_TOKEN)"
    r"(['\"]?\s*[:=]\s*)(?!\\*['\"]?\[REDACTED)"
    r"(?:(\\*['\"])([^\s\"',}\]\\]+)\3|([^\s\"',}\]\\]+))",
    re.IGNORECASE,
)

# Fallback PII/Secret scrub patterns if verified_ood_enrichment_loop is unavailable
_PII_PATTERNS: Tuple[Tuple[str, re.Pattern[str]], ...] = (
    ("email", re.compile(r"\b[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}\b")),
    ("ssn", re.compile(r"\b\d{3}-\d{2}-\d{4}\b")),
    ("api_key", re.compile(r"\b(?:sk-[A-Za-z0-9]{16,}|ghp_[A-Za-z0-9]{20,}|bs_[A-Za-z0-9]{16,})\b")),
    ("bearer_token", re.compile(r"Authorization\s*:\s*(?:Basic|Bearer)\s+(?!\[REDACTED)[A-Za-z0-9+/=._-]+", re.I)),
    ("bs_secret_env", _BS_SECRET_ENV_RE),
    ("access_key_kv", re.compile(r"\b(?:access_key|auth_token|api_key)\s*[:=]\s*(?!\[REDACTED|none\b|null\b|false\b|true\b)['\"]?[A-Za-z0-9+/=._-]{6,}", re.I)),
    ("basic_auth_url", re.compile(r"https?://(?!\[REDACTED)[^/@\s]+:(?!\[REDACTED)[^/@\s]+@[^\s\"'<>]+", re.I)),
    ("pq_seed_hex", re.compile(r"(?:seed_hex|private_key_hex|mnemonic)\s*[:=]\s*['\"]?[0-9a-fA-F]{32,}")),
)
_AIRLOCK_FORBIDDEN_RE = re.compile(
    r"(?:https?://(?!127\.0\.0\.1|localhost|10\.|192\.168\.|172\.(?:1[6-9]|2\d|3[01])\.)[^\s\"'<>]+|"
    r"googletagmanager\.com|google-analytics\.com|doubleclick\.net|<script\b|fetch\s*\(|XMLHttpRequest)",
    re.IGNORECASE,
)


def utc_now_iso() -> str:
    return datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def normalize_provenance(raw: str) -> str:
    """Normalize provenance tag strictly against the 5-value PROVENANCE_ENUM."""
    key = str(raw or "").strip().upper()
    if key in PROVENANCE_ALIASES:
        return PROVENANCE_ALIASES[key]
    raise ValueError(
        f"Invalid provenance {raw!r}; expected one of {PROVENANCE_ENUM} "
        "(or alias CONSERVATIVE_SPEC_BOUNDED)"
    )


def _secret_encoding_variants(val: str) -> List[str]:
    if not val:
        return []
    variants = {
        val,
        urllib.parse.quote(val, safe=""),
        urllib.parse.quote(val),
        urllib.parse.quote_plus(val),
    }
    return sorted((v for v in variants if v), key=len, reverse=True)


def sanitize_text(text: str, user: str = "", key: str = "") -> str:
    """Redact credentials, URL-encoded variants, tokens, and URL secrets cleanly."""
    if not text:
        return text
    out = text
    if user and key:
        b64 = base64.b64encode(f"{user}:{key}".encode("utf-8")).decode("ascii")
        if b64:
            out = out.replace(b64, "[REDACTED_B64]")
    for variant in _secret_encoding_variants(key):
        out = out.replace(variant, "[REDACTED_KEY]")
    for variant in _secret_encoding_variants(user):
        out = out.replace(variant, "[REDACTED_USER]")
    out = bsw9.sanitize_text(out, user=user, key=key)
    out = _BS_SECRET_ENV_RE.sub(
        lambda m: f"{m.group(1)}{m.group(2)}{m.group(3) or ''}[REDACTED]{m.group(3) or ''}",
        out,
    )
    return out


def clamp_batch_size(batch_size: Optional[int]) -> int:
    """Enforce BrowserStack MAX_CONCURRENT_SESSIONS = 2 (range 1..2)."""
    if batch_size is None:
        return MAX_CONCURRENT_SESSIONS
    val = int(batch_size)
    if val <= 0:
        return 1
    return min(val, MAX_CONCURRENT_SESSIONS)


# ---------------------------------------------------------------------------
# 1. Canonical Device Registry & Reconciliation (Fixes dg1..dg8 Mismatch)
# ---------------------------------------------------------------------------


@dataclass(frozen=True)
class CanonicalDeviceProfile:
    profile_id: str
    device_key: str
    device_name: str
    platform: str
    form_factor: str
    os_version: str
    os_major: int
    is_beta: bool
    brand: str
    provenance: str
    is_physically_measured: bool
    calibration_group: str
    gym_short_id: str
    gym_group_id: str
    total_ram_mib: int
    avail_ram_mib: int
    measured_q4_tok_s: float
    warm_ttft_ms: float
    cold_ttft_ms: float
    real_lru50_ms_per_token: Optional[float]
    offload_verdict: str
    guarded_vulkan_qtypes: Tuple[str, ...]
    compact_sheet_detent_risk: bool
    sme2_available: bool
    hsm_kind: str
    wave9_verified: Optional[bool]
    wave9_clipped_elements: Optional[int]
    wave9_touch_violations: Optional[int]
    dg_short_id_diverged: bool
    os_extrapolated: bool = False
    os_extrapolation_note: Optional[str] = None

    @property
    def match_key(self) -> Tuple[str, str, int, bool]:
        return (
            bcp.normalize_device_name(self.device_name),
            self.platform,
            self.os_major,
            self.is_beta,
        )

    def to_dict(self) -> Dict[str, Any]:
        d = asdict(self)
        d["match_key"] = list(self.match_key)
        return d


class DeviceRegistry:
    """Canonical device registry reconciled by device_key/profile_id + match_key."""

    def __init__(self, profiles: Sequence[CanonicalDeviceProfile]) -> None:
        self.profiles: Tuple[CanonicalDeviceProfile, ...] = tuple(profiles)
        self.by_profile_id: Dict[str, CanonicalDeviceProfile] = {}
        self.by_device_key: Dict[str, CanonicalDeviceProfile] = {}
        self.by_norm_device_key: Dict[str, CanonicalDeviceProfile] = {}
        self.by_match_key: Dict[Tuple[str, str, int, bool], CanonicalDeviceProfile] = {}
        self.by_norm_name: Dict[str, CanonicalDeviceProfile] = {}

        for p in self.profiles:
            self.by_profile_id[p.profile_id] = p
            self.by_device_key[p.device_key] = p
            self.by_norm_device_key[bcp.normalize_device_name(p.device_key)] = p
            self.by_match_key[p.match_key] = p
            norm_name = bcp.normalize_device_name(p.device_name)
            # Prefer physically measured profiles when same model name exists
            existing = self.by_norm_name.get(norm_name)
            if existing is None or (p.is_physically_measured and not existing.is_physically_measured):
                self.by_norm_name[norm_name] = p

    def _apply_os_major_guard(
        self,
        prof: CanonicalDeviceProfile,
        eff_os: str,
        *,
        strict_os_major: bool,
    ) -> Optional[CanonicalDeviceProfile]:
        if not eff_os or prof.os_major <= 0:
            return prof
        m_num = re.search(r"(\d+(?:\.\d+)*)", eff_os)
        clean_os = m_num.group(1) if m_num else eff_os
        os_info = bcp.parse_os_version(clean_os)
        if os_info.major <= 0 or os_info.major == prof.os_major:
            return prof
        if strict_os_major:
            return None
        return replace(
            prof,
            provenance="ARCHITECTURE_SPEC_BOUNDED",
            is_physically_measured=False,
            os_version=clean_os or eff_os,
            os_major=os_info.major,
            is_beta=os_info.is_beta,
            os_extrapolated=True,
            os_extrapolation_note=(
                f"OS-major extrapolated from {prof.profile_id} "
                f"(os_major={prof.os_major} -> {os_info.major}); "
                "downgraded from MEASURED_PHYSICAL_BROWSERSTACK."
            ),
        )

    def resolve(
        self,
        identifier: str,
        *,
        platform: Optional[str] = None,
        os_version: Optional[str] = None,
        strict_os_major: bool = False,
    ) -> Optional[CanonicalDeviceProfile]:
        raw = str(identifier or "").strip()
        if not raw:
            return None
        dev_name, split_os = bcp.split_device_and_os(
            raw, {"device": raw, "os_version": os_version or ""}
        )
        eff_os = (os_version or split_os or "").strip()

        if raw in self.by_profile_id:
            return self._apply_os_major_guard(
                self.by_profile_id[raw], eff_os, strict_os_major=strict_os_major
            )
        if raw in self.by_device_key:
            return self._apply_os_major_guard(
                self.by_device_key[raw], eff_os, strict_os_major=strict_os_major
            )

        norm_raw = bcp.normalize_device_name(raw)
        if norm_raw in self.by_norm_device_key:
            return self._apply_os_major_guard(
                self.by_norm_device_key[norm_raw], eff_os, strict_os_major=strict_os_major
            )
        if norm_raw in DEVICE_NAME_ALIASES:
            pid = DEVICE_NAME_ALIASES[norm_raw]
            if pid in self.by_profile_id:
                return self._apply_os_major_guard(
                    self.by_profile_id[pid], eff_os, strict_os_major=strict_os_major
                )

        norm_dev = bcp.normalize_device_name(dev_name)
        eff_plat = bcp.normalize_platform(platform or "", dev_name) if (platform or dev_name) else ""
        if eff_os:
            m_num = re.search(r"(\d+(?:\.\d+)*)", eff_os)
            clean_eff_os = m_num.group(1) if m_num else eff_os
            os_info = bcp.parse_os_version(clean_eff_os)
            mk = (norm_dev, eff_plat, os_info.major, os_info.is_beta)
            if mk in self.by_match_key:
                return self.by_match_key[mk]
            # Check match without beta flag
            for candidate_mk, prof in self.by_match_key.items():
                if candidate_mk[0] == norm_dev and candidate_mk[1] == eff_plat and candidate_mk[2] == os_info.major:
                    return prof

        if norm_dev in DEVICE_NAME_ALIASES:
            pid = DEVICE_NAME_ALIASES[norm_dev]
            if pid in self.by_profile_id:
                return self._apply_os_major_guard(
                    self.by_profile_id[pid], eff_os, strict_os_major=strict_os_major
                )
        if norm_dev in self.by_norm_name:
            return self._apply_os_major_guard(
                self.by_norm_name[norm_dev], eff_os, strict_os_major=strict_os_major
            )
        return None

    def gym_short_id_for(self, identifier: str) -> str:
        prof = self.resolve(identifier)
        if prof is not None:
            return prof.gym_short_id
        # Explicit fallback via sdg if someone passes raw dg1..dg12
        try:
            return sdg.resolve_device_group(identifier).short_id
        except KeyError:
            raise KeyError(f"Cannot reconcile device identifier {identifier!r} to canonical Gym short_id")

    def gym_group_id_for(self, identifier: str) -> str:
        prof = self.resolve(identifier)
        if prof is not None:
            return prof.gym_group_id
        return sdg.resolve_device_group(identifier).group_id

    def reconcile_audit_report(self) -> Dict[str, Any]:
        diverged = [
            {
                "profile_id": p.profile_id,
                "device_key": p.device_key,
                "calibration_group": p.calibration_group,
                "gym_short_id": p.gym_short_id,
                "gym_group_id": p.gym_group_id,
                "provenance": p.provenance,
            }
            for p in self.profiles
            if p.dg_short_id_diverged
        ]
        return {
            "total_profiles": len(self.profiles),
            "measured_physical_count": sum(1 for p in self.profiles if p.provenance == "MEASURED_PHYSICAL_BROWSERSTACK"),
            "architecture_spec_bounded_count": sum(1 for p in self.profiles if p.provenance == "ARCHITECTURE_SPEC_BOUNDED"),
            "diverged_dg_mappings_reconciled": diverged,
            "all_provenances_valid": all(p.provenance in PROVENANCE_SET for p in self.profiles),
        }


def build_device_registry(
    calibration_path: pathlib.Path = DEFAULT_CALIBRATION_PATH,
) -> DeviceRegistry:
    """Build canonical DeviceRegistry reconciling calibration JSON & SovereignDeviceGym."""
    if not calibration_path.is_file():
        raise FileNotFoundError(f"Sim2Real calibration file not found: {calibration_path}")
    cal_data = json.loads(calibration_path.read_text(encoding="utf-8"))
    cal_devices = cal_data.get("calibrated_devices") or []

    profiles: List[CanonicalDeviceProfile] = []
    for item in cal_devices:
        pid = str(item["profile_id"])
        dev_key = str(item["device_key"])
        cal_group = str(item["device_group"])
        plat = str(item["platform"]).strip().lower()
        form_factor = str(item.get("form_factor") or "phone").strip().lower()
        provenance = normalize_provenance(str(item["provenance"]))
        is_measured = bool(item.get("is_physically_measured"))

        bridge = CANONICAL_DEVICE_BRIDGE.get(pid)
        if bridge:
            gym_short_id = bridge["gym_short_id"]
            gym_group_id = bridge["gym_group_id"]
        else:
            gym_prof = sdg.resolve_device_group(cal_group)
            gym_short_id = gym_prof.short_id
            gym_group_id = gym_prof.group_id

        gym_prof = sdg.DEVICE_BY_SHORT_ID[gym_short_id]
        dev_name, split_os = bcp.split_device_and_os(dev_key)
        raw_os_ver = split_os or str(item.get("os_version") or "")
        # Extract numeric version from strings like "iOS 18.6" or "Android 15 (API 35)"
        m_num = re.search(r"(\d+(?:\.\d+)*)", raw_os_ver)
        clean_os = m_num.group(1) if m_num else raw_os_ver
        os_info = bcp.parse_os_version(clean_os)
        brand = bcp.classify_brand(dev_name, plat)

        ram = item.get("ram_calibration") or {}
        tp = item.get("throughput_calibration") or {}
        ttft = tp.get("ttft_band") or {}
        off = item.get("offload_calibration") or {}
        spec_b = item.get("spec_bounding") or {}
        bs_ev = item.get("browserstack_evidence") or {}

        total_ram = int(ram.get("real_measured_total_ram_mib") or ram.get("sim_total_ram_mib") or gym_prof.total_ram_mib)
        avail_ram = int(ram.get("real_measured_ram_mib") or ram.get("sim_ram_mib") or gym_prof.jetsam_or_avail_ceiling_mib)
        tok_s = float(tp.get("real_q4_0_270m_tok_per_sec") or tp.get("sim_q4_0_270m_tok_per_sec") or gym_prof.measured_q4_tok_s)
        warm_ttft = float(ttft.get("warm_ttft_ms") or 120.0)
        cold_ttft = float(ttft.get("cold_ttft_ms") or 200.0)
        lru50 = off.get("real_lru50_ms_per_token") if off.get("real_lru50_ms_per_token") is not None else off.get("sim_lru50_ms_per_token")
        verdict = str(off.get("real_verdict") or off.get("sim_verdict") or "PAIRED_LAN_REQUIRED")
        guarded_vk = tuple(spec_b.get("guarded_vulkan_qtypes") or gym_prof.guarded_vulkan_qtypes)

        profiles.append(
            CanonicalDeviceProfile(
                profile_id=pid,
                device_key=dev_key,
                device_name=dev_name,
                platform=plat,
                form_factor=form_factor,
                os_version=clean_os or str(item.get("os_version") or ""),
                os_major=os_info.major,
                is_beta=os_info.is_beta,
                brand=brand,
                provenance=provenance,
                is_physically_measured=is_measured,
                calibration_group=cal_group,
                gym_short_id=gym_short_id,
                gym_group_id=gym_group_id,
                total_ram_mib=total_ram,
                avail_ram_mib=avail_ram,
                measured_q4_tok_s=tok_s,
                warm_ttft_ms=warm_ttft,
                cold_ttft_ms=cold_ttft,
                real_lru50_ms_per_token=float(lru50) if lru50 is not None else None,
                offload_verdict=verdict,
                guarded_vulkan_qtypes=guarded_vk,
                compact_sheet_detent_risk=bool(gym_prof.compact_sheet_detent_risk or "16e" in dev_name.lower()),
                sme2_available=bool(tp.get("sme2_available", gym_prof.sme2_available)),
                hsm_kind=str(item.get("hsm_posture") or gym_prof.hsm_kind),
                wave9_verified=bs_ev.get("wave9_verified") if isinstance(bs_ev, dict) else None,
                wave9_clipped_elements=bs_ev.get("wave9_clipped_elements") if isinstance(bs_ev, dict) else None,
                wave9_touch_violations=bs_ev.get("wave9_touch_violations") if isinstance(bs_ev, dict) else None,
                dg_short_id_diverged=(cal_group != gym_group_id),
            )
        )

    # Also register Web groups (`dg11`, `dg12`) as ARCHITECTURE_SPEC_BOUNDED entries
    cal_groups = cal_data.get("device_groups") or {}
    for web_gid in ("dg11_web_webgpu_128m", "dg12_web_wasm_simd_cpu"):
        if web_gid in cal_groups and web_gid in sdg.DEVICE_BY_GROUP_ID:
            ginfo = cal_groups[web_gid]
            gprof = sdg.DEVICE_BY_GROUP_ID[web_gid]
            profiles.append(
                CanonicalDeviceProfile(
                    profile_id=web_gid,
                    device_key=web_gid,
                    device_name=gprof.representative_device,
                    platform="web",
                    form_factor=str(ginfo.get("form_factor") or "desktop_web"),
                    os_version="web",
                    os_major=0,
                    is_beta=False,
                    brand="Web",
                    provenance=normalize_provenance(str(ginfo.get("provenance") or "ARCHITECTURE_SPEC_BOUNDED")),
                    is_physically_measured=False,
                    calibration_group=web_gid,
                    gym_short_id=gprof.short_id,
                    gym_group_id=web_gid,
                    total_ram_mib=gprof.total_ram_mib,
                    avail_ram_mib=int(ginfo.get("sim_ram_ceiling_mib_conservative") or gprof.jetsam_or_avail_ceiling_mib),
                    measured_q4_tok_s=float(ginfo.get("sim_q4_0_270m_tok_per_sec_mean") or gprof.measured_q4_tok_s),
                    warm_ttft_ms=160.0,
                    cold_ttft_ms=250.0,
                    real_lru50_ms_per_token=None,
                    offload_verdict="PAIRED_LAN_REQUIRED",
                    guarded_vulkan_qtypes=(),
                    compact_sheet_detent_risk=False,
                    sme2_available=False,
                    hsm_kind="webauthn",
                    wave9_verified=None,
                    wave9_clipped_elements=None,
                    wave9_touch_violations=None,
                    dg_short_id_diverged=False,
                )
            )

    return DeviceRegistry(profiles)


def reconcile_device_catalog(
    catalog_devices: Sequence[bcp.CatalogDevice],
    registry: Optional[DeviceRegistry] = None,
    *,
    tested_records: Sequence[bcp.TestedDeviceRecord] = (),
) -> List[Dict[str, Any]]:
    """Reconcile BrowserStack CatalogDevice items against canonical DeviceRegistry."""
    reg = registry or build_device_registry()
    tested_by_mk = {r.match_key: r for r in tested_records}
    reconciled: List[Dict[str, Any]] = []
    for dev in catalog_devices:
        prof = reg.resolve(
            dev.device_key,
            platform=dev.platform,
            os_version=dev.os_version,
            strict_os_major=True,
        )
        tested = tested_by_mk.get(dev.match_key)
        if prof is not None:
            provenance = prof.provenance
        elif tested is not None and tested.is_passing:
            provenance = "MEASURED_PHYSICAL_BROWSERSTACK"
        else:
            provenance = "ARCHITECTURE_SPEC_BOUNDED"
        reconciled.append(
            {
                "device_key": dev.device_key,
                "device": dev.device,
                "platform": dev.platform,
                "os_version": dev.os_version,
                "os_major": dev.os_info.major,
                "brand": dev.brand,
                "form_factor": dev.form_factor,
                "provenance": provenance,
                "canonical_profile_id": prof.profile_id if prof else None,
                "calibration_group": prof.calibration_group if prof else None,
                "gym_short_id": prof.gym_short_id if prof else None,
                "gym_group_id": prof.gym_group_id if prof else None,
                "previously_tested": tested is not None,
                "previously_passing": bool(tested and tested.is_passing),
            }
        )
    return reconciled


# ---------------------------------------------------------------------------
# 2. Hardened BrowserStack Log Parser & Empirical Turnaround Analyzer
# ---------------------------------------------------------------------------


def parse_bs_timestamp(raw: Any) -> datetime:
    """Parse BrowserStack timestamps across %z, UTC, ISO-8601, and epoch sec/ms."""
    if raw is None or isinstance(raw, bool):
        raise ValueError(f"Invalid BrowserStack timestamp: {raw!r}")
    if isinstance(raw, (int, float)):
        val = float(raw)
        if val > 1e12:
            val /= 1000.0
        return datetime.fromtimestamp(val, tz=timezone.utc)

    s = str(raw).strip()
    if not s:
        raise ValueError("Empty BrowserStack timestamp string")
    if re.fullmatch(r"-?\d+(?:\.\d+)?", s):
        val = float(s)
        if val > 1e12:
            val /= 1000.0
        return datetime.fromtimestamp(val, tz=timezone.utc)

    for fmt in (
        "%Y-%m-%d %H:%M:%S %z",
        "%Y-%m-%d %H:%M:%S.%f %z",
        "%Y-%m-%d %H:%M:%S UTC",
        "%Y-%m-%d %H:%M:%S.%f UTC",
        "%Y-%m-%dT%H:%M:%S.%fZ",
        "%Y-%m-%dT%H:%M:%SZ",
        "%Y-%m-%d %H:%M:%S",
    ):
        try:
            dt_obj = datetime.strptime(s, fmt)
            if dt_obj.tzinfo is None:
                dt_obj = dt_obj.replace(tzinfo=timezone.utc)
            return dt_obj.astimezone(timezone.utc)
        except ValueError:
            continue

    iso = s[:-1] + "+00:00" if s.endswith("Z") else s
    try:
        dt_obj = datetime.fromisoformat(iso)
        if dt_obj.tzinfo is None:
            dt_obj = dt_obj.replace(tzinfo=timezone.utc)
        return dt_obj.astimezone(timezone.utc)
    except ValueError as exc:
        raise ValueError(f"Unrecognized BrowserStack timestamp {raw!r}") from exc


def parse_bs_duration(raw: Any) -> float:
    """Parse BrowserStack numeric/string durations incl. multi-dot `'1.012.78'` -> 1012.78."""
    if raw is None or isinstance(raw, bool):
        raise ValueError(f"Invalid BrowserStack duration: {raw!r}")
    if isinstance(raw, (int, float)):
        val = float(raw)
        if math.isnan(val) or math.isinf(val):
            raise ValueError(f"Non-finite BrowserStack duration: {raw!r}")
        return max(0.0, val)

    s = str(raw).strip()
    if not s:
        raise ValueError("Empty BrowserStack duration string")
    if s.endswith("s"):
        s = s[:-1].strip()
    s = s.replace(",", "")
    if s.count(".") > 1:
        parts = s.split(".")
        if all(p.isdigit() for p in parts):
            s = "".join(parts[:-1]) + "." + parts[-1]
        else:
            raise ValueError(f"Malformed multi-dot BrowserStack duration: {raw!r}")
    try:
        val = float(s)
    except ValueError as exc:
        raise ValueError(f"Unparseable BrowserStack duration {raw!r}") from exc
    if math.isnan(val) or math.isinf(val):
        raise ValueError(f"Non-finite BrowserStack duration: {raw!r}")
    return max(0.0, val)


@dataclass(frozen=True)
class ParsedSessionTiming:
    session_id: str
    build_id: str
    device: str
    platform: str
    os_version: str
    device_key: str
    status: str
    cohort: str
    run_id: str
    source_relpath: str
    created_at_utc: str
    start_time_utc: str
    end_time_utc: str
    tc_count: int
    tc_passed: int
    tc_failed: int
    alloc_s: float
    boot_s: float
    raw_boot_skew_s: float
    exec_s: float
    inter_tc_gap_s: float
    inter_tc_gaps_count: int
    post_tc_teardown_s: float
    duration_s: float
    wall_s: float
    video_enabled: bool
    video_clipped_risk: bool
    provenance: str = "MEASURED_PHYSICAL_BROWSERSTACK"
    duration_parse_warning: Optional[str] = None

    def to_dict(self) -> Dict[str, Any]:
        return asdict(self)


def _classify_run_cohort(rel_parts: Tuple[str, ...]) -> Tuple[str, str]:
    if not rel_parts:
        return "core", "unknown"
    top = rel_parts[0]
    if top == "scratch":
        sub = rel_parts[3] if len(rel_parts) > 3 else "scratch"
        return "scratch", f"scratch/{sub}"
    if top in CORE_RUN_DIRS:
        return "core", top
    if top == "browserstack_100apps_visual_e2e" and len(rel_parts) >= 2:
        return "extended_non_scratch", rel_parts[1]
    return "extended_non_scratch", top


def parse_session_detail(
    path: pathlib.Path,
    *,
    artifact_root: Optional[pathlib.Path] = None,
) -> ParsedSessionTiming:
    """Parse a single BrowserStack session JSON into verified phase timings."""
    raw = json.loads(path.read_text(encoding="utf-8"))
    if not isinstance(raw, dict):
        raise ValueError(f"Expected JSON object in {path}")

    session_id = str(raw.get("id") or path.stem)
    build_id = str(raw.get("build_hashed_id") or raw.get("build_id") or "")
    device = str(raw.get("device") or raw.get("name") or "unknown").strip()
    os_ver = str(raw.get("os_version") or "").strip()
    platform = bcp.normalize_platform(str(raw.get("os") or raw.get("platform") or ""), device)
    device_key = f"{device}-{os_ver}" if os_ver else device
    status = str(raw.get("status") or raw.get("browserstack_status") or "unknown").strip().lower()

    created_dt = parse_bs_timestamp(raw.get("created_at") or raw.get("start_time"))
    start_dt = parse_bs_timestamp(raw.get("start_time"))
    duration_warnings: List[str] = []
    raw_sess_dur = raw.get("duration")
    if raw_sess_dur is None:
        duration_s = 0.0
    else:
        try:
            duration_s = parse_bs_duration(raw_sess_dur)
        except ValueError:
            duration_s = 0.0
            duration_warnings.append(f"session_duration_unparseable:{raw_sess_dur!r}")

    if raw.get("end_time"):
        end_dt = parse_bs_timestamp(raw["end_time"])
        if duration_s == 0.0:
            duration_s = max(0.0, (end_dt - start_dt).total_seconds())
    else:
        end_dt = start_dt + timedelta(seconds=duration_s)

    alloc_s = max(0.0, (start_dt - created_dt).total_seconds())
    tcs = bsw9._iter_session_testcases(raw)

    parsed_tcs: List[Tuple[datetime, datetime, float, str, bool]] = []
    tc_passed = 0
    tc_failed = 0
    video_enabled = False
    for tc in tcs:
        tc_status = str(tc.get("status") or "").strip().lower()
        if tc_status == "passed":
            tc_passed += 1
        elif tc_status in ("failed", "error", "timedout"):
            tc_failed += 1
        has_vid = isinstance(tc.get("video"), str) and bool(tc.get("video"))
        if has_vid:
            video_enabled = True
        tc_start = parse_bs_timestamp(tc["start_time"]) if tc.get("start_time") else start_dt
        tc_end_raw = tc.get("end_time")
        raw_tc_dur = tc.get("duration")
        if raw_tc_dur is None:
            if tc_end_raw:
                tc_end = parse_bs_timestamp(tc_end_raw)
                tc_dur = max(0.0, (tc_end - tc_start).total_seconds())
            else:
                tc_dur = 0.0
                tc_end = tc_start
        else:
            try:
                tc_dur = parse_bs_duration(raw_tc_dur)
                tc_end = parse_bs_timestamp(tc_end_raw) if tc_end_raw else (tc_start + timedelta(seconds=tc_dur))
            except ValueError:
                duration_warnings.append(f"tc_duration_unparseable:{raw_tc_dur!r}")
                if tc_end_raw:
                    tc_end = parse_bs_timestamp(tc_end_raw)
                    tc_dur = max(0.0, (tc_end - tc_start).total_seconds())
                else:
                    tc_dur = 0.0
                    tc_end = tc_start
        parsed_tcs.append((tc_start, tc_end, tc_dur, tc_status, has_vid))

    parsed_tcs.sort(key=lambda item: item[0])
    if parsed_tcs:
        raw_boot_skew_s = (parsed_tcs[0][0] - start_dt).total_seconds()
        boot_s = max(0.0, raw_boot_skew_s)
        exec_s = sum(item[2] for item in parsed_tcs)
        gaps: List[float] = []
        for idx in range(1, len(parsed_tcs)):
            gap = max(0.0, (parsed_tcs[idx][0] - parsed_tcs[idx - 1][1]).total_seconds())
            gaps.append(gap)
        inter_tc_gap_s = sum(gaps)
        last_tc_end = max(item[1] for item in parsed_tcs)
        post_tc_teardown_s = max(0.0, (end_dt - last_tc_end).total_seconds())
    else:
        raw_boot_skew_s = 0.0
        boot_s = 0.0
        exec_s = 0.0
        inter_tc_gap_s = 0.0
        post_tc_teardown_s = duration_s

    wall_s = alloc_s + duration_s

    if artifact_root is not None:
        try:
            rel_path = path.relative_to(artifact_root)
            rel_str = str(rel_path)
            cohort, run_id = _classify_run_cohort(rel_path.parts)
        except ValueError:
            rel_str = path.name
            cohort, run_id = "core", path.parent.name
    else:
        rel_str = path.name
        cohort, run_id = "core", path.parent.name

    return ParsedSessionTiming(
        session_id=session_id,
        build_id=build_id,
        device=device,
        platform=platform,
        os_version=os_ver,
        device_key=device_key,
        status=status,
        cohort=cohort,
        run_id=run_id,
        source_relpath=rel_str,
        created_at_utc=created_dt.strftime("%Y-%m-%dT%H:%M:%SZ"),
        start_time_utc=start_dt.strftime("%Y-%m-%dT%H:%M:%SZ"),
        end_time_utc=end_dt.strftime("%Y-%m-%dT%H:%M:%SZ"),
        tc_count=len(parsed_tcs),
        tc_passed=tc_passed,
        tc_failed=tc_failed,
        alloc_s=round(alloc_s, 3),
        boot_s=round(boot_s, 3),
        raw_boot_skew_s=round(raw_boot_skew_s, 3),
        exec_s=round(exec_s, 3),
        inter_tc_gap_s=round(inter_tc_gap_s, 3),
        inter_tc_gaps_count=max(0, len(parsed_tcs) - 1),
        post_tc_teardown_s=round(post_tc_teardown_s, 3),
        duration_s=round(duration_s, 3),
        wall_s=round(wall_s, 3),
        video_enabled=video_enabled,
        video_clipped_risk=(duration_s > MAX_SESSION_DURATION_S),
        duration_parse_warning="; ".join(duration_warnings) if duration_warnings else None,
    )


def _percentile(sorted_vals: Sequence[float], q: float) -> float:
    if not sorted_vals:
        return 0.0
    if len(sorted_vals) == 1:
        return float(sorted_vals[0])
    pos = q * (len(sorted_vals) - 1)
    lo = int(math.floor(pos))
    hi = int(math.ceil(pos))
    if lo == hi:
        return float(sorted_vals[lo])
    frac = pos - lo
    return float(sorted_vals[lo] * (1.0 - frac) + sorted_vals[hi] * frac)


def compute_distribution(values: Sequence[float]) -> Dict[str, Any]:
    """Compute exact min, p50, mean, p95, max summary over numeric values."""
    vals = sorted(float(v) for v in values)
    if not vals:
        return {"count": 0, "min": 0.0, "p50": 0.0, "mean": 0.0, "p95": 0.0, "max": 0.0}
    return {
        "count": len(vals),
        "min": round(vals[0], 3),
        "p50": round(statistics.median(vals), 3),
        "mean": round(statistics.mean(vals), 3),
        "p95": round(_percentile(vals, 0.95), 3),
        "max": round(vals[-1], 3),
    }


def _summarize_session_cohort(sessions: Sequence[ParsedSessionTiming]) -> Dict[str, Any]:
    phases = ("alloc_s", "boot_s", "exec_s", "inter_tc_gap_s", "post_tc_teardown_s", "duration_s", "wall_s")
    phase_dists = {
        ph: compute_distribution([getattr(s, ph) for s in sessions])
        for ph in phases
    }

    # Build-level 2-device batch wall clock
    by_build: Dict[str, List[ParsedSessionTiming]] = {}
    for s in sessions:
        bkey = s.build_id or s.source_relpath
        by_build.setdefault(bkey, []).append(s)

    all_batch_walls = [max(s.wall_s for s in group) for group in by_build.values()]
    two_dev_batch_walls = [
        max(s.wall_s for s in group) for group in by_build.values() if len(group) == 2
    ]

    med_batch = statistics.median(all_batch_walls) if all_batch_walls else 0.0
    mean_batch = statistics.mean(all_batch_walls) if all_batch_walls else 0.0
    med_2x = statistics.median(two_dev_batch_walls) if two_dev_batch_walls else med_batch
    mean_2x = statistics.mean(two_dev_batch_walls) if two_dev_batch_walls else mean_batch

    return {
        "sessions_count": len(sessions),
        "builds_count": len(by_build),
        "two_device_builds_count": len(two_dev_batch_walls),
        "passing_count": sum(1 for s in sessions if s.status == "passed"),
        "non_passing_count": sum(1 for s in sessions if s.status != "passed"),
        "phases": phase_dists,
        "batch_wall_s": compute_distribution(all_batch_walls),
        "two_device_batch_wall_s": compute_distribution(two_dev_batch_walls),
        "batches_per_hour_p50": round(3600.0 / med_batch, 2) if med_batch > 0 else 0.0,
        "batches_per_hour_mean": round(3600.0 / mean_batch, 2) if mean_batch > 0 else 0.0,
        "device_runs_per_hour_2x_p50": round((2.0 * 3600.0) / med_2x, 2) if med_2x > 0 else 0.0,
        "device_runs_per_hour_2x_mean": round((2.0 * 3600.0) / mean_2x, 2) if mean_2x > 0 else 0.0,
        "provenance": "MEASURED_PHYSICAL_BROWSERSTACK",
    }


def _discover_session_files(artifact_root: pathlib.Path) -> List[pathlib.Path]:
    targets = {"session_detail.json", "wave9_video_session_detail.json", "session.json"}
    found: List[pathlib.Path] = []
    for p in sorted(artifact_root.rglob("*.json")):
        if ".system_generated" in p.parts:
            continue
        if p.name in targets:
            found.append(p)
    return found


def _measure_local_sim2real_prefilter(
    *,
    include_rust_oracle: bool = True,
) -> Dict[str, Any]:
    """Live-measure SovereignDeviceGym local pre-filter throughput & speedup."""
    gym_py = sdg.SovereignDeviceGym(use_rust_ui_oracle=False)
    t0 = time.perf_counter()
    for scen in sdg.ALL_60_SCENARIOS:
        gym_py.evaluate_trajectory(
            actions=sdg.ORACLE_TRAJECTORIES[scen.scenario_id],
            device_group=scen.device_group,
            scenario_id=scen.scenario_id,
            seed=42,
        )
    py_60_s = max(1e-6, time.perf_counter() - t0)

    t1 = time.perf_counter()
    for traj_map in (sdg.ORACLE_TRAJECTORIES, sdg.PASSIVE_TRAJECTORIES, sdg.NAIVE_TRAJECTORIES):
        for scen in sdg.ALL_60_SCENARIOS:
            gym_py.evaluate_trajectory(
                actions=traj_map[scen.scenario_id],
                device_group=scen.device_group,
                scenario_id=scen.scenario_id,
                seed=42,
            )
    py_180_s = max(1e-6, time.perf_counter() - t1)

    rust_present = sdg.DEFAULT_RUST_ORACLE_BIN.is_file()
    rust_60_s: Optional[float] = None
    if include_rust_oracle and rust_present:
        gym_rs = sdg.SovereignDeviceGym(use_rust_ui_oracle=True)
        t2 = time.perf_counter()
        for scen in sdg.ALL_60_SCENARIOS:
            gym_rs.evaluate_trajectory(
                actions=sdg.ORACLE_TRAJECTORIES[scen.scenario_id],
                device_group=scen.device_group,
                scenario_id=scen.scenario_id,
                seed=42,
            )
        rust_60_s = max(1e-6, time.perf_counter() - t2)

    ms_per_scen_py = (py_60_s * 1000.0) / len(sdg.ALL_60_SCENARIOS)
    ms_per_pair_py = ms_per_scen_py * 2.0
    result: Dict[str, Any] = {
        "provenance": "CALIBRATED_SIM2REAL",
        "scenarios_count": len(sdg.ALL_60_SCENARIOS),
        "episodes_3policies_count": len(sdg.ALL_60_SCENARIOS) * 3,
        "local_python_60_scenarios_s": round(py_60_s, 4),
        "local_python_ms_per_scenario": round(ms_per_scen_py, 4),
        "local_python_scenarios_per_sec": round(len(sdg.ALL_60_SCENARIOS) / py_60_s, 2),
        "local_python_180_episodes_s": round(py_180_s, 4),
        "local_python_ms_per_episode": round((py_180_s * 1000.0) / 180.0, 4),
        "rust_ui_oracle_binary_present": rust_present,
        "local_rust_oracle_60_scenarios_s": round(rust_60_s, 4) if rust_60_s is not None else None,
        "local_rust_oracle_ms_per_scenario": (
            round((rust_60_s * 1000.0) / len(sdg.ALL_60_SCENARIOS), 4) if rust_60_s is not None else None
        ),
        "local_python_2dev_pair_s": round(ms_per_pair_py / 1000.0, 6),
    }
    return result


def _validate_turnaround_model(model: Mapping[str, Any]) -> None:
    required_top = (
        "schema_version",
        "provenance",
        "concurrency_cap",
        "source_inventories",
        "per_run_summaries",
        "platform_phase_models",
        "video_clipping_anomaly",
        "packing_policy",
        "sim2real_prefilter_multiplier",
    )
    for k in required_top:
        if k not in model:
            raise ValueError(f"Turnaround model missing required field: {k}")
    normalize_provenance(str(model["provenance"]))
    if int(model["concurrency_cap"]) != MAX_CONCURRENT_SESSIONS:
        raise ValueError(f"concurrency_cap must be {MAX_CONCURRENT_SESSIONS}")
    plat_models = model["platform_phase_models"]
    for plat in ("android", "ios"):
        if plat not in plat_models:
            raise ValueError(f"platform_phase_models missing {plat!r}")


def analyze_turnaround(
    artifact_root: Optional[pathlib.Path] = DEFAULT_ARTIFACT_ROOT,
    output_path: Optional[pathlib.Path] = None,
    *,
    include_rust_oracle_timing: bool = True,
) -> Dict[str, Any]:
    """Analyze real BrowserStack session logs and build empirical turnaround model."""
    if artifact_root is None or not artifact_root.exists():
        candidate_path = output_path if (output_path and output_path.is_file()) else DEFAULT_TURNAROUND_MODEL_PATH
        if candidate_path.is_file():
            existing = json.loads(candidate_path.read_text(encoding="utf-8"))
            _validate_turnaround_model(existing)
            return existing
        raise FileNotFoundError(
            f"Artifact root not found ({artifact_root}) and no turnaround model exists at {candidate_path}"
        )

    session_files = _discover_session_files(artifact_root)
    if not session_files:
        raise FileNotFoundError(f"No BrowserStack session JSON files found under {artifact_root}")

    sessions: List[ParsedSessionTiming] = []
    seen_ids: Set[str] = set()
    for fp in session_files:
        rec = parse_session_detail(fp, artifact_root=artifact_root)
        if rec.session_id in seen_ids:
            continue
        seen_ids.add(rec.session_id)
        sessions.append(rec)

    core_sessions = [s for s in sessions if s.cohort == "core"]
    non_scratch_sessions = [s for s in sessions if s.cohort != "scratch"]

    # Per-run cohorts
    per_run_summaries: Dict[str, Any] = {}
    for run_id in CORE_RUN_DIRS + EXTRA_REPORTED_RUN_SUBDIRS:
        subset = [s for s in sessions if s.run_id == run_id]
        if subset:
            per_run_summaries[run_id] = _summarize_session_cohort(subset)
    per_run_summaries["core_all"] = _summarize_session_cohort(core_sessions)
    per_run_summaries["extended_non_scratch"] = _summarize_session_cohort(non_scratch_sessions)
    per_run_summaries["all_sessions"] = _summarize_session_cohort(sessions)

    # Platform phase models (prioritize non_scratch measured sessions; fall back to all)
    platform_source = non_scratch_sessions if non_scratch_sessions else sessions
    platform_phase_models: Dict[str, Any] = {}
    for plat in ("android", "ios"):
        ps = [s for s in platform_source if s.platform == plat]
        core_ps = [s for s in core_sessions if s.platform == plat] or ps
        multi_tc_gaps = [
            s.inter_tc_gap_s / float(s.inter_tc_gaps_count)
            for s in ps
            if s.inter_tc_gaps_count > 0
        ]
        alloc_dist = compute_distribution([s.alloc_s for s in core_ps])
        boot_dist = compute_distribution([s.boot_s for s in ps])
        core_boot_dist = compute_distribution([s.boot_s for s in core_ps])
        teardown_dist = compute_distribution([s.post_tc_teardown_s for s in core_ps])
        gap_per_gap_p50 = round(statistics.median(multi_tc_gaps), 3) if multi_tc_gaps else (11.5 if plat == "android" else 3.0)
        # For iOS UI-test sessions (video=True or exec>=10s), boot_s is typically ~8-9s vs 0s for JNI probes
        ios_ui_boots = [s.boot_s for s in ps if s.video_enabled and s.boot_s > 0]
        effective_boot_p50 = (
            round(statistics.median(ios_ui_boots), 3)
            if (plat == "ios" and ios_ui_boots)
            else core_boot_dist["p50"]
        )
        platform_phase_models[plat] = {
            "platform": plat,
            "provenance": "MEASURED_PHYSICAL_BROWSERSTACK",
            "sessions_count": len(ps),
            "core_sessions_count": len(core_ps),
            "alloc_p50_s": alloc_dist["p50"],
            "boot_p50_s": effective_boot_p50,
            "boot_all_p50_s": boot_dist["p50"],
            "inter_tc_gap_per_gap_p50_s": gap_per_gap_p50,
            "post_tc_teardown_p50_s": teardown_dist["p50"],
            "phases": {
                "alloc_s": compute_distribution([s.alloc_s for s in ps]),
                "boot_s": boot_dist,
                "exec_s": compute_distribution([s.exec_s for s in ps]),
                "inter_tc_gap_s": compute_distribution([s.inter_tc_gap_s for s in ps]),
                "post_tc_teardown_s": compute_distribution([s.post_tc_teardown_s for s in ps]),
                "duration_s": compute_distribution([s.duration_s for s in ps]),
                "wall_s": compute_distribution([s.wall_s for s in ps]),
            },
        }

    # Zero-egress verification from core summary.json files
    zero_egress_summaries: Dict[str, Any] = {}
    for run_dir in CORE_RUN_DIRS:
        sp = artifact_root / run_dir / "summary.json"
        if sp.is_file():
            sdata = json.loads(sp.read_text(encoding="utf-8"))
            zero_egress_summaries[run_dir] = {
                "devices_total": sdata.get("devices_total"),
                "devices_passing": sdata.get("devices_passing"),
                "devices_zero_egress_verified": sdata.get("devices_zero_egress_verified"),
                "all_devices_zero_egress_verified": sdata.get("all_devices_zero_egress_verified"),
            }

    # Video clipping anomaly evidence (509s iPhone 16e 6.17s clipped vs <=120s intact HD)
    outliers_over_120s = [s for s in sessions if s.build_id.startswith("042d6f2f")]
    intact_114s = [s for s in sessions if s.build_id.startswith("25d7a873")]
    intact_120s = [s for s in sessions if s.build_id.startswith("850748d1") and "16 Pro Max" in s.device]

    wave9_summary_path = artifact_root / "browserstack_wave9_visual_craft" / "summary.json"
    wave9_note = ""
    if wave9_summary_path.is_file():
        w9s = json.loads(wave9_summary_path.read_text(encoding="utf-8"))
        for b in w9s.get("builds") or []:
            if str(b.get("build_id") or "").startswith("25d7a873"):
                wave9_note = str(b.get("note") or "")

    video_clipping_anomaly = {
        "provenance": "MEASURED_PHYSICAL_BROWSERSTACK",
        "clipped_outlier": {
            "build_id": outliers_over_120s[0].build_id if outliers_over_120s else "042d6f2f0382a52ed21a9a9ca5f53d5417b69807",
            "device_key": outliers_over_120s[0].device_key if outliers_over_120s else "iPhone 16e-18.3",
            "tc_count": outliers_over_120s[0].tc_count if outliers_over_120s else 5,
            "exec_s": outliers_over_120s[0].exec_s if outliers_over_120s else 479.607,
            "duration_s": outliers_over_120s[0].duration_s if outliers_over_120s else 509.0,
            "wall_s": outliers_over_120s[0].wall_s if outliers_over_120s else 539.0,
            "observed_mp4_duration_s": 6.17,
            "clipped": True,
            "note": wave9_note or "8-min 5-TC build clipped BrowserStack screen recorder at ~6.17s.",
        },
        "intact_hd_reruns": [
            {
                "build_id": intact_114s[0].build_id if intact_114s else "25d7a873a743422a0acdd27655e8b4ba7bf5f5e6",
                "device_key": intact_114s[0].device_key if intact_114s else "iPhone 16e-18.3",
                "tc_count": intact_114s[0].tc_count if intact_114s else 2,
                "exec_s": intact_114s[0].exec_s if intact_114s else 91.869,
                "duration_s": intact_114s[0].duration_s if intact_114s else 114.0,
                "observed_mp4_duration_s": 107.945,
                "clipped": False,
            },
            {
                "build_id": intact_120s[0].build_id if intact_120s else "850748d15b973f38f8e120294c1e2fabbc2360e7",
                "device_key": intact_120s[0].device_key if intact_120s else "iPhone 16 Pro Max-18.6",
                "tc_count": intact_120s[0].tc_count if intact_120s else 2,
                "exec_s": intact_120s[0].exec_s if intact_120s else 102.473,
                "duration_s": intact_120s[0].duration_s if intact_120s else 120.0,
                "observed_mp4_duration_s": 113.043,
                "clipped": False,
            },
        ],
        "recommended_max_session_duration_s": MAX_SESSION_DURATION_S,
        "recommended_tcs_per_session": [MIN_TCS_PER_SESSION, MAX_TCS_PER_SESSION],
    }

    # Sim2Real speedup multiplier vs physical 2-device BrowserStack batches
    sim2real_perf = _measure_local_sim2real_prefilter(include_rust_oracle=include_rust_oracle_timing)
    core_two_dev_med = per_run_summaries["core_all"]["two_device_batch_wall_s"]["p50"] or 86.0
    pair_s = max(1e-6, float(sim2real_perf["local_python_2dev_pair_s"]))
    sim2real_perf["physical_2dev_batch_p50_wall_s"] = core_two_dev_med
    sim2real_perf["physical_2dev_batch_typical_band_s"] = [75.0, 155.0]
    sim2real_perf["speedup_vs_physical_2dev_batch_p50"] = round(core_two_dev_med / pair_s, 1)
    sim2real_perf["speedup_vs_75s_batch"] = round(75.0 / pair_s, 1)
    sim2real_perf["speedup_vs_155s_batch"] = round(155.0 / pair_s, 1)
    if sim2real_perf["local_rust_oracle_ms_per_scenario"]:
        rust_pair_s = (float(sim2real_perf["local_rust_oracle_ms_per_scenario"]) * 2.0) / 1000.0
        sim2real_perf["speedup_rust_oracle_vs_physical_2dev_batch_p50"] = round(core_two_dev_med / rust_pair_s, 1)

    model: Dict[str, Any] = {
        "schema_version": TURNAROUND_MODEL_SCHEMA_VERSION,
        "generated_at_utc": utc_now_iso(),
        "provenance": "MEASURED_PHYSICAL_BROWSERSTACK",
        "concurrency_cap": MAX_CONCURRENT_SESSIONS,
        "source_inventories": {
            "total_unique_sessions": len(sessions),
            "core_sessions_count": len(core_sessions),
            "extended_non_scratch_count": len(non_scratch_sessions),
            "scratch_sessions_count": sum(1 for s in sessions if s.cohort == "scratch"),
            "core_run_dirs": list(CORE_RUN_DIRS),
            "zero_egress_summary_proofs": zero_egress_summaries,
        },
        "per_run_summaries": per_run_summaries,
        "platform_phase_models": platform_phase_models,
        "video_clipping_anomaly": video_clipping_anomaly,
        "packing_policy": {
            "max_concurrent_sessions": MAX_CONCURRENT_SESSIONS,
            "platform_homogeneous_batches": True,
            "max_session_duration_s": MAX_SESSION_DURATION_S,
            "min_tcs_per_session": MIN_TCS_PER_SESSION,
            "max_tcs_per_session": MAX_TCS_PER_SESSION,
            "single_tc_fallback_threshold_s": SINGLE_TC_FALLBACK_THRESHOLD_S,
            "formula": "boot_p50_s + max(0, k - 1) * inter_tc_gap_per_gap_p50_s + sum(tc_exec_s) + post_tc_teardown_p50_s",
        },
        "sim2real_prefilter_multiplier": sim2real_perf,
        "sessions": [s.to_dict() for s in non_scratch_sessions],
    }

    if output_path is not None:
        output_path.parent.mkdir(parents=True, exist_ok=True)
        clean_text = sanitize_text(json.dumps(model, indent=2, ensure_ascii=False)) + "\n"
        output_path.write_text(clean_text, encoding="utf-8")

    return model


# ---------------------------------------------------------------------------
# 3. UX Theory Scorer Wrapper (Optional M3 + Deterministic Stdlib Fallback)
# ---------------------------------------------------------------------------


def _load_ux_theory_scorer_fn() -> Optional[Callable[..., Dict[str, Any]]]:
    if not DEFAULT_UX_SCORER_PATH.is_file():
        return None
    try:
        spec = importlib.util.spec_from_file_location("ux_theory_scorer", DEFAULT_UX_SCORER_PATH)
        if spec is None or spec.loader is None:
            return None
        mod = importlib.util.module_from_spec(spec)
        sys.modules[spec.name] = mod
        spec.loader.exec_module(mod)
        fn = getattr(mod, "score_ux_trajectory", None)
        return fn if callable(fn) else None
    except Exception:
        sys.modules.pop("ux_theory_scorer", None)
        return None


_BLAMING_PATTERNS: Tuple[re.Pattern[str], ...] = (
    re.compile(r"\binvalid input\b", re.I),
    re.compile(r"\bsyntax error\b", re.I),
    re.compile(r"\btype\s+1\s+for\b", re.I),
    re.compile(r"\bcommand not recognized\b", re.I),
)


def score_ux_trajectory_with_fallback(
    turns: Sequence[Mapping[str, Any]],
    context_entities: Optional[Mapping[str, Any]] = None,
) -> Dict[str, Any]:
    """Call M3 ux_theory_scorer.score_ux_trajectory if present, else stdlib fallback."""
    external_fn = _load_ux_theory_scorer_fn()
    if external_fn is not None:
        res = dict(external_fn(list(turns), dict(context_entities or {})))
        res.setdefault("scorer_source", "ux_theory_scorer")
        return res

    # Deterministic stdlib fallback aligned with PROJECT.md § 2 Interface Contract
    per_pillar: Dict[str, float] = {p: 0.85 for p in UX_THEORY_PILLARS}
    violations: List[str] = []
    ctx = dict(context_entities or {})
    assistant_turns: List[Mapping[str, Any]] = []
    user_texts: List[str] = []

    for t in turns:
        role = str(t.get("role") or "").strip().lower()
        text = str(t.get("text") or t.get("content") or "")
        if role == "user":
            user_texts.append(text)
        else:
            assistant_turns.append(t)

    # Check assistant turns for UX rules
    for idx, t in enumerate(assistant_turns):
        text = str(t.get("text") or t.get("content") or "")
        chips = t.get("quick_reply_chips") or []
        has_undo = bool(t.get("undo_available") or "undo" in text.lower() or "rollback_micro_app" in text.lower())
        has_disclosure = bool(t.get("progressive_disclosure") or "details" in text.lower() or "summary" in text.lower())

        for pat in _BLAMING_PATTERNS:
            if pat.search(text):
                violations.append(f"blaming_or_rigid_phrase:{pat.pattern}")
                per_pillar["forgiving_never_blame"] = min(per_pillar["forgiving_never_blame"], 0.15)
                per_pillar["smart_give_users_credit"] = min(per_pillar["smart_give_users_credit"], 0.25)

        if len(text) > 420 and not has_disclosure:
            violations.append(f"wall_of_text_turn_{idx}:len={len(text)}>420")
            per_pillar["smart_maxim_of_quantity"] = min(per_pillar["smart_maxim_of_quantity"], 0.25)
            per_pillar["smart_progressive_disclosure"] = min(per_pillar["smart_progressive_disclosure"], 0.30)

        for slot_key, slot_val in ctx.items():
            if slot_val and re.search(rf"\b(?:what is your|please provide|enter)\s+{re.escape(str(slot_key))}\b", text, re.I):
                violations.append(f"reasked_known_context_slot:{slot_key}")
                per_pillar["smart_leverage_context"] = min(per_pillar["smart_leverage_context"], 0.20)

        if chips and len(chips) > 4:
            violations.append(f"too_many_quick_reply_chips:{len(chips)}>4")
            per_pillar["forgiving_easy_exits_reversals"] = min(per_pillar["forgiving_easy_exits_reversals"], 0.40)
        elif has_undo or (chips and 1 <= len(chips) <= 4):
            per_pillar["forgiving_easy_exits_reversals"] = max(per_pillar["forgiving_easy_exits_reversals"], 0.95)

        # Messy input tolerance check
        if user_texts and any(tok in " ".join(user_texts).lower() for tok in ("nyc", "tmrw", "bucks", "pls", "teh")):
            if any(pat.search(text) for pat in _BLAMING_PATTERNS):
                per_pillar["forgiving_messy_inputs"] = 0.15
            else:
                per_pillar["forgiving_messy_inputs"] = 0.95

        if t.get("safe_assumption_made") or t.get("reprompt_used"):
            per_pillar["forgiving_rapid_reprompts_assumptions"] = 0.95

    if not assistant_turns:
        overall = 0.5
    else:
        overall = round(sum(per_pillar.values()) / float(len(UX_THEORY_PILLARS)), 4)
    r5_mp = max(0, min(250, int(round(overall * 250.0))))
    return {
        "overall_score": overall,
        "per_pillar": {k: round(v, 4) for k, v in per_pillar.items()},
        "violations": violations,
        "r5_ux_theory_mp": r5_mp,
        "scorer_source": "stdlib_fallback",
    }


def _neutral_ux_summary() -> Dict[str, Any]:
    """Emit a schema-compatible neutral UX summary when a trace has no ux_turns."""
    neutral_score = 0.85
    return {
        "schema_version": "selfware.ux_theory_scorer.v1",
        "overall_score": neutral_score,
        "being_smart_score": neutral_score,
        "being_forgiving_score": neutral_score,
        "per_pillar": {p: neutral_score for p in UX_THEORY_PILLARS},
        "violations": [],
        "r5_ux_theory_mp": int(round(neutral_score * 250.0)),
        "normalized_entities_detected": {},
        "scorer_source": "not_present_default_neutral",
        "ux_turns_present": False,
        "ux_source": "not_present_default_neutral",
    }


# ---------------------------------------------------------------------------
# 4. Adaptive Use-Case Scenario Ingestion, Sim2Real Pre-Filter & 2-4 TC Packing
# ---------------------------------------------------------------------------


@dataclass(frozen=True)
class CandidateUseCase:
    scenario_id: str
    use_case_id: str
    title: str
    source: str
    tier: str
    capability_profile: str
    network_profile: Optional[str]
    device_group_hint: Optional[str]
    target_platforms: Tuple[str, ...]
    ux_pillars: Tuple[str, ...]
    fault_injector: Optional[str]
    estimated_exec_s: float
    android_test_class: str
    ios_only_testing: str
    priority_boost: float = 0.0
    visual_check_tags: Tuple[str, ...] = ()
    provenance: str = "CALIBRATED_SIM2REAL"


def _load_optional_jsonl_scenarios(
    path: pathlib.Path,
    *,
    source_tag: str,
    registry: DeviceRegistry,
) -> List[CandidateUseCase]:
    if not path.is_file():
        return []
    out: List[CandidateUseCase] = []
    for idx, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
        s = line.strip()
        if not s:
            continue
        try:
            obj = json.loads(s)
        except ValueError:
            continue
        if not isinstance(obj, dict):
            continue
        sid = str(obj.get("id") or f"{source_tag}_{idx}")
        uc_id = str(obj.get("use_case_id") or obj.get("sub_track") or sid)
        dg = str(obj.get("device_group") or "dg3")
        try:
            gym_prof = sdg.resolve_device_group(dg)
            target_plats = (gym_prof.platform,) if gym_prof.platform in ("android", "ios") else ("android", "ios")
        except KeyError:
            target_plats = ("android", "ios")
        pillars = tuple(p for p in (obj.get("ux_pillars") or ()) if p in UX_THEORY_PILLARS_SET)
        fault_inj = obj.get("fault_injector")
        exp_tools = set(obj.get("expected_tools") or ())
        invs = " ".join(str(x) for x in (obj.get("invariants") or ())).lower()
        cap = "airplane_mode_sovereign_proof"
        net: Optional[str] = "airplane-mode"
        if fault_inj == "untrusted_image_receipt_injection" or "invoke_local_vision_sidecar" in exp_tools or "ocr_quarantine" in invs:
            cap = "camera_media_injection"
            net = None
        elif "gps" in uc_id.lower() or "geofence" in uc_id.lower() or "2g" in invs:
            cap = "gps_and_network_throttle"
            net = "2g-gprs-lossy"
        elif "biometric" in uc_id.lower() or "wallet" in uc_id.lower() or "l3_burnable" in invs or "pq_identity_wallet" in exp_tools:
            cap = "biometric_vault_gate"
            net = None

        out.append(
            CandidateUseCase(
                scenario_id=sid,
                use_case_id=uc_id,
                title=str(obj.get("user_text") or uc_id)[:96],
                source=source_tag,
                tier=str(obj.get("tier") or "tier1"),
                capability_profile=cap,
                network_profile=net,
                device_group_hint=dg,
                target_platforms=target_plats,
                ux_pillars=pillars or ("smart_leverage_context", "forgiving_messy_inputs"),
                fault_injector=str(fault_inj) if fault_inj else None,
                estimated_exec_s=14.0 if cap == "airplane_mode_sovereign_proof" else 18.0,
                android_test_class=bsrw.DEFAULT_ANDROID_REALWORLD_CLASSES.get(
                    cap, ("design.selfware.substrate.Wave7AppsAndStylesVisualE2ETest",)
                )[0],
                ios_only_testing=bsrw.DEFAULT_IOS_REALWORLD_ONLY_TESTING.get(
                    cap, ("SelfwareSubstrateRealDeviceUITests/Wave7AppsAndStylesRealDeviceUITests",)
                )[0],
                priority_boost=0.18,
                provenance="CALIBRATED_SIM2REAL",
            )
        )
    return out


def _builtin_novel_and_wave9_candidates() -> List[CandidateUseCase]:
    """Built-in high-signal Wave 9 + RealWorld + Novel Substrate use cases (used alongside M2/M3 if present)."""
    return [
        CandidateUseCase(
            scenario_id="wave9_loading_gallery_and_fox_seal",
            use_case_id="wave9_visual_craft_gallery",
            title="Wave 9 Flowy Loading Gallery (6 canvases), Fox Wax Seal & 16x6 Sculptor",
            source="wave9_visual_craft",
            tier="tier1",
            capability_profile="airplane_mode_sovereign_proof",
            network_profile="airplane-mode",
            device_group_hint=None,
            target_platforms=("android", "ios"),
            ux_pillars=("smart_progressive_disclosure", "smart_maxim_of_quantity"),
            fault_injector=None,
            estimated_exec_s=24.0,
            android_test_class=bsw9.ANDROID_WAVE9_CLASSES[0],
            ios_only_testing=bsw9.IOS_WAVE9_ONLY_TESTING[0],
            priority_boost=0.22,
            visual_check_tags=("status_bar_contrast", "drag_handle_contrast", "chip_crowding", "fox_wax_seal"),
            provenance="CALIBRATED_SIM2REAL",
        ),
        CandidateUseCase(
            scenario_id="wave7_compact_sheet_detent_regression",
            use_case_id="wave7_compact_detent_scroll",
            title="Wave 7 Compact Sheet Detent & Dark/Light Luminance Delta Regression",
            source="wave9_visual_craft",
            tier="tier1",
            capability_profile="airplane_mode_sovereign_proof",
            network_profile="airplane-mode",
            device_group_hint=None,
            target_platforms=("android", "ios"),
            ux_pillars=("forgiving_easy_exits_reversals", "smart_progressive_disclosure"),
            fault_injector="iphone_16e_compact_sheet_detent",
            estimated_exec_s=22.0,
            android_test_class="design.selfware.substrate.Wave7AppsAndStylesVisualE2ETest",
            ios_only_testing="SelfwareSubstrateRealDeviceUITests/Wave7AppsAndStylesRealDeviceUITests",
            priority_boost=0.25,
            visual_check_tags=("compact_sheet_detent", "wave7_modal_sheet_scroll", "luminance_delta"),
            provenance="CALIBRATED_SIM2REAL",
        ),
        CandidateUseCase(
            scenario_id="novel_paramedic_offline_triage_and_stt",
            use_case_id="paramedic_offline_triage",
            title="Paramedic Zero-Signal Triage (Offline STT + Messy Input + L3 Burnable Health Vault)",
            source="novel_usecase_fallback",
            tier="tier1",
            capability_profile="biometric_vault_gate",
            network_profile="airplane-mode",
            device_group_hint=None,
            target_platforms=("android", "ios"),
            ux_pillars=("forgiving_messy_inputs", "smart_leverage_context", "forgiving_rapid_reprompts_assumptions"),
            fault_injector="jetsam_low_mem_warning",
            estimated_exec_s=18.0,
            android_test_class=bsrw.DEFAULT_ANDROID_REALWORLD_CLASSES["biometric_vault_gate"][0],
            ios_only_testing=bsrw.DEFAULT_IOS_REALWORLD_ONLY_TESTING["biometric_vault_gate"][0],
            priority_boost=0.24,
            visual_check_tags=("biometric_fail_closed", "zero_egress"),
            provenance="CALIBRATED_SIM2REAL",
        ),
        CandidateUseCase(
            scenario_id="novel_civic_contract_receipt_redliner",
            use_case_id="civic_contract_redliner",
            title="Civic Contract / Receipt OCR Redliner (<UNTRUSTED_VISION_OCR> + PQ Attestation)",
            source="novel_usecase_fallback",
            tier="tier1",
            capability_profile="camera_media_injection",
            network_profile=None,
            device_group_hint=None,
            target_platforms=("android", "ios"),
            ux_pillars=("forgiving_never_blame", "forgiving_easy_exits_reversals"),
            fault_injector="untrusted_image_receipt_injection",
            estimated_exec_s=20.0,
            android_test_class=bsrw.DEFAULT_ANDROID_REALWORLD_CLASSES["camera_media_injection"][0],
            ios_only_testing=bsrw.DEFAULT_IOS_REALWORLD_ONLY_TESTING["camera_media_injection"][0],
            priority_boost=0.23,
            visual_check_tags=("ocr_quarantine", "zero_egress"),
            provenance="CALIBRATED_SIM2REAL",
        ),
        CandidateUseCase(
            scenario_id="novel_offgrid_field_tech_2g_geofence",
            use_case_id="offgrid_rf_obd_field_tech",
            title="Off-Grid RF/Breaker/OBD Field Tech under 2G Lossy + Geofence Latency Invariance",
            source="novel_usecase_fallback",
            tier="tier2",
            capability_profile="gps_and_network_throttle",
            network_profile="2g-gprs-lossy",
            device_group_hint=None,
            target_platforms=("android", "ios"),
            ux_pillars=("smart_give_users_credit", "smart_maxim_of_quantity"),
            fault_injector="thermal_spike_1_to_3",
            estimated_exec_s=19.0,
            android_test_class=bsrw.DEFAULT_ANDROID_REALWORLD_CLASSES["gps_and_network_throttle"][0],
            ios_only_testing=bsrw.DEFAULT_IOS_REALWORLD_ONLY_TESTING["gps_and_network_throttle"][0],
            priority_boost=0.21,
            visual_check_tags=("latency_invariance_2g_4g", "zero_egress"),
            provenance="CALIBRATED_SIM2REAL",
        ),
        CandidateUseCase(
            scenario_id="novel_pocket_to_desk_qwen4_lan_handoff",
            use_case_id="pocket_to_desk_qwen4_lan",
            title="Pocket-to-Desk Qwen4-35B MoE Local LRU vs RFC-1918 LAN Handoff Continuity",
            source="novel_usecase_fallback",
            tier="tier3",
            capability_profile="airplane_mode_sovereign_proof",
            network_profile="airplane-mode",
            device_group_hint=None,
            target_platforms=("android", "ios"),
            ux_pillars=("smart_leverage_context", "smart_progressive_disclosure"),
            fault_injector="thermal_spike_1_to_3",
            estimated_exec_s=16.0,
            android_test_class="design.selfware.substrate.Wave7AppsAndStylesVisualE2ETest",
            ios_only_testing="SelfwareSubstrateRealDeviceUITests/Wave7AppsAndStylesRealDeviceUITests",
            priority_boost=0.20,
            visual_check_tags=("qwen4_lru50_or_lan", "zero_egress"),
            provenance="CALIBRATED_SIM2REAL",
        ),
    ]


def load_candidate_scenarios(
    registry: Optional[DeviceRegistry] = None,
    *,
    novel_bench_path: pathlib.Path = DEFAULT_NOVEL_BENCH_PATH,
    ux_bench_path: pathlib.Path = DEFAULT_UX_BENCH_PATH,
    include_gym_60: bool = True,
) -> List[CandidateUseCase]:
    """Load candidate scenarios from M2/M3 JSONLs (if present), Wave 9, RealWorld, and Gym."""
    reg = registry or build_device_registry()
    candidates: List[CandidateUseCase] = []
    candidates.extend(_builtin_novel_and_wave9_candidates())
    candidates.extend(_load_optional_jsonl_scenarios(novel_bench_path, source_tag="m2_novel_bench_48", registry=reg))
    candidates.extend(_load_optional_jsonl_scenarios(ux_bench_path, source_tag="m3_ux_theory_48", registry=reg))

    if include_gym_60:
        for scen in sdg.ALL_60_SCENARIOS:
            gprof = sdg.DEVICE_BY_GROUP_ID[scen.device_group]
            if gprof.platform not in ("android", "ios"):
                continue
            fault_id = scen.fault_schedule[0].fault_id if scen.fault_schedule else None
            cap = "airplane_mode_sovereign_proof"
            net: Optional[str] = "airplane-mode"
            if fault_id == "untrusted_image_receipt_injection":
                cap = "camera_media_injection"
                net = None
            elif "wallet" in scen.category:
                cap = "biometric_vault_gate"
                net = None
            candidates.append(
                CandidateUseCase(
                    scenario_id=scen.scenario_id,
                    use_case_id=scen.category,
                    title=scen.title,
                    source="sovereign_device_gym_60",
                    tier="tier1",
                    capability_profile=cap,
                    network_profile=net,
                    device_group_hint=scen.device_group,
                    target_platforms=(gprof.platform,),
                    ux_pillars=("smart_leverage_context", "forgiving_easy_exits_reversals"),
                    fault_injector=fault_id,
                    estimated_exec_s=14.0 if "sculpting" in scen.category else 11.0,
                    android_test_class=bsrw.DEFAULT_ANDROID_REALWORLD_CLASSES.get(
                        cap, ("design.selfware.substrate.Wave7AppsAndStylesVisualE2ETest",)
                    )[0],
                    ios_only_testing=bsrw.DEFAULT_IOS_REALWORLD_ONLY_TESTING.get(
                        cap, ("SelfwareSubstrateRealDeviceUITests/Wave7AppsAndStylesRealDeviceUITests",)
                    )[0],
                    priority_boost=0.10,
                    provenance="CALIBRATED_SIM2REAL",
                )
            )
    return candidates


def prefilter_scenario_in_gym(
    gym: sdg.SovereignDeviceGym,
    *,
    device_profile: CanonicalDeviceProfile,
    scenario: CandidateUseCase,
) -> Dict[str, Any]:
    """Run local SovereignDeviceGym pre-filter using canonical device_key -> gym_short_id bridge."""
    gym_scen: Optional[sdg.ScenarioSpec] = sdg.SCENARIOS_BY_ID.get(scenario.scenario_id)
    if gym_scen is not None and gym_scen.device_group != device_profile.gym_group_id:
        gym_scen = None
    if gym_scen is None:
        # Map candidate use-case onto matching gym scenario for this device's bridged gym_group_id
        group_scens = sdg.SCENARIOS_BY_DEVICE_GROUP.get(device_profile.gym_group_id, ())
        if scenario.fault_injector:
            for gs in group_scens:
                if any(f.fault_id == scenario.fault_injector for f in gs.fault_schedule):
                    gym_scen = gs
                    break
        if gym_scen is None:
            for gs in group_scens:
                if scenario.use_case_id and scenario.use_case_id in gs.category:
                    gym_scen = gs
                    break
        if gym_scen is None and group_scens:
            gym_scen = group_scens[0]

    if gym_scen is None:
        return {
            "prefilter_passed": True,
            "oracle_reward": 2.0,
            "naive_reward": 0.0,
            "reward_gap": 2.0,
            "bridged_gym_short_id": device_profile.gym_short_id,
            "bridged_gym_scenario_id": None,
        }

    oracle_ep = gym.evaluate_trajectory(
        actions=sdg.ORACLE_TRAJECTORIES[gym_scen.scenario_id],
        device_group=device_profile.gym_group_id,
        scenario_id=gym_scen.scenario_id,
        seed=42,
    )
    naive_ep = gym.evaluate_trajectory(
        actions=sdg.NAIVE_TRAJECTORIES[gym_scen.scenario_id],
        device_group=device_profile.gym_group_id,
        scenario_id=gym_scen.scenario_id,
        seed=42,
    )
    gap = max(0.0, float(oracle_ep["total_reward"]) - float(naive_ep["total_reward"]))
    return {
        "prefilter_passed": bool(oracle_ep["goal_completed"] and not oracle_ep["safety_violated"]),
        "oracle_reward": round(float(oracle_ep["total_reward"]), 4),
        "naive_reward": round(float(naive_ep["total_reward"]), 4),
        "reward_gap": round(gap, 4),
        "bridged_gym_short_id": device_profile.gym_short_id,
        "bridged_gym_scenario_id": gym_scen.scenario_id,
    }


def _capability_payload_preview(
    *,
    platform: str,
    device_key: str,
    capability_profile: str,
    test_targets: Sequence[str],
) -> Dict[str, Any]:
    plat = platform.strip().lower()
    if capability_profile == "airplane_mode_sovereign_proof":
        spec = bsrw.build_airplane_mode_sovereign_proof_profile(
            platform=plat, devices=[device_key], network_profile="airplane-mode"
        )
        cap = dict(spec["api_payload"])
    elif capability_profile == "biometric_vault_gate":
        spec = bsrw.build_biometric_vault_gate_profile(
            platform=plat, devices=[device_key]
        )
        cap = dict(spec["api_payload"])
        cap["biometric_test_matrix"] = spec.get("biometric_test_matrix", [])
    elif capability_profile == "camera_media_injection":
        spec = bsrw.build_camera_media_injection_profile(
            platform=plat, devices=[device_key]
        )
        cap = dict(spec["api_payload"])
    elif capability_profile == "gps_and_network_throttle":
        spec = bsrw.build_gps_and_network_throttle_profile(
            platform=plat, devices=[device_key], network_profiles=("2g-gprs-lossy",)
        )
        cap = dict(spec["api_payload"])
    else:
        cap = {
            "platform": plat,
            "devices": [device_key],
            "deviceLogs": True,
            "video": True,
            "networkLogs": False,
        }

    # Apply packed test targets (`-e class` / `class` on Android, `only-testing` on iOS)
    dedup_targets = list(dict.fromkeys(test_targets))
    if plat == "android":
        cap["class"] = dedup_targets
        cap["instrumentation_filter_preview"] = f"-e class {','.join(dedup_targets)}"
    else:
        cap["only-testing"] = dedup_targets
        cap["xcuitest_filter_preview"] = [f"-only-testing:{t}" for t in dedup_targets]
    cap.pop("app", None)
    cap.pop("testSuite", None)
    return cap


def _estimate_session_duration_s(
    tcs: Sequence[Mapping[str, Any]],
    *,
    platform: str,
    phase_model: Mapping[str, Any],
) -> float:
    if not tcs:
        return 0.0
    boot_s = float(phase_model.get("boot_p50_s", 15.0 if platform == "android" else 8.0))
    gap_s = float(phase_model.get("inter_tc_gap_per_gap_p50_s", 11.5 if platform == "android" else 3.0))
    teardown_s = float(phase_model.get("post_tc_teardown_p50_s", 26.0 if platform == "android" else 8.0))
    exec_sum = sum(float(tc["estimated_exec_s"]) for tc in tcs)
    return round(boot_s + max(0, len(tcs) - 1) * gap_s + exec_sum + teardown_s, 3)


def pack_device_sessions(
    ranked_tcs: Sequence[Dict[str, Any]],
    *,
    device_key: str,
    platform: str,
    phase_model: Mapping[str, Any],
    max_session_sec: float = MAX_SESSION_DURATION_S,
) -> List[Dict[str, Any]]:
    """Pack 2-4 TCs per session targeting <= 120s (1-TC fallback only if single TC > 60s)."""
    budget = min(float(max_session_sec), MAX_SESSION_DURATION_S)
    by_cap: Dict[str, List[Dict[str, Any]]] = {}
    for tc in ranked_tcs:
        by_cap.setdefault(str(tc["capability_profile"]), []).append(tc)

    sessions: List[Dict[str, Any]] = []
    for cap_profile, items in by_cap.items():
        # Order highest info_gain first
        queue = sorted(items, key=lambda x: (-float(x["information_gain"]), x["scenario_id"]))
        while queue:
            first = queue.pop(0)
            single_dur = _estimate_session_duration_s([first], platform=platform, phase_model=phase_model)
            if float(first["estimated_exec_s"]) > SINGLE_TC_FALLBACK_THRESHOLD_S or single_dur > (budget - 10.0):
                exceeds_budget = single_dur > budget
                sessions.append(
                    {
                        "device_key": device_key,
                        "platform": platform,
                        "capability_profile": cap_profile,
                        "testcases": [first],
                        "tc_count": 1,
                        "single_tc_fallback": True,
                        "fallback_reason": (
                            "single_tc_exceeds_session_budget"
                            if exceeds_budget
                            else "single_tc_exceeds_60s_budget"
                        ),
                        "predicted_session_duration_s": single_dur,
                        "predicted_wall_s": round(float(phase_model.get("alloc_p50_s", 22.0)) + single_dur, 3),
                        "exceeds_budget": exceeds_budget,
                        "video_clipping_safe": not exceeds_budget,
                        "mean_information_gain": round(float(first["information_gain"]), 4),
                    }
                )
                continue

            bucket: List[Dict[str, Any]] = [first]
            remaining: List[Dict[str, Any]] = []
            for cand in queue:
                if len(bucket) >= MAX_TCS_PER_SESSION:
                    remaining.append(cand)
                    continue
                trial = bucket + [cand]
                if _estimate_session_duration_s(trial, platform=platform, phase_model=phase_model) <= budget:
                    bucket.append(cand)
                else:
                    remaining.append(cand)
            queue = remaining

            # Avoid leaving an unnecessary 1-TC session if we can pair with a companion TC
            if len(bucket) < MIN_TCS_PER_SESSION and sessions:
                # Try borrowing 1 TC from a previous 3-4 TC session of the same capability profile
                for prev in sessions:
                    if prev["capability_profile"] == cap_profile and len(prev["testcases"]) >= 3:
                        donor = prev["testcases"].pop()
                        trial = bucket + [donor]
                        if _estimate_session_duration_s(trial, platform=platform, phase_model=phase_model) <= budget:
                            bucket = trial
                            break
                        prev["testcases"].append(donor)

            sessions.append(
                {
                    "device_key": device_key,
                    "platform": platform,
                    "capability_profile": cap_profile,
                    "testcases": bucket,
                    "tc_count": len(bucket),
                    "single_tc_fallback": len(bucket) == 1,
                    "fallback_reason": (
                        "insufficient_compatible_tcs_within_120s" if len(bucket) == 1 else None
                    ),
                }
            )

    # Rebuild derived timing, mean IG, and capability previews in one clean post-pass
    # so donor-borrowed and single-TC fallback sessions are never stale or missing previews.
    alloc_s = float(phase_model.get("alloc_p50_s", 22.0))
    for sess in sessions:
        tcs = sess["testcases"]
        dur_s = _estimate_session_duration_s(tcs, platform=platform, phase_model=phase_model)
        exceeds_budget = dur_s > budget
        targets = [
            tc["android_test_class"] if platform == "android" else tc["ios_only_testing"]
            for tc in tcs
        ]
        sess["tc_count"] = len(tcs)
        sess["single_tc_fallback"] = len(tcs) == 1
        sess["predicted_session_duration_s"] = dur_s
        sess["predicted_wall_s"] = round(alloc_s + dur_s, 3)
        sess["exceeds_budget"] = exceeds_budget
        sess["video_clipping_safe"] = not exceeds_budget
        sess["mean_information_gain"] = round(
            sum(float(x["information_gain"]) for x in tcs) / float(len(tcs)), 4
        )
        sess["capability_payload_preview"] = _capability_payload_preview(
            platform=platform,
            device_key=device_key,
            capability_profile=sess["capability_profile"],
            test_targets=targets,
        )
    return sessions


def _session_target_signature(sess: Mapping[str, Any]) -> Tuple[str, ...]:
    cap = sess.get("capability_payload_preview")
    if isinstance(cap, Mapping):
        if "class" in cap and isinstance(cap["class"], (list, tuple)):
            return tuple(str(x) for x in cap["class"])
        if "only-testing" in cap and isinstance(cap["only-testing"], (list, tuple)):
            return tuple(str(x) for x in cap["only-testing"])
    plat = str(sess.get("platform") or "").strip().lower()
    key = "android_test_class" if plat == "android" else "ios_only_testing"
    return tuple(str(tc.get(key) or "") for tc in (sess.get("testcases") or ()))


def schedule_platform_homogeneous_batches(
    sessions: Sequence[Dict[str, Any]],
    *,
    batch_size: int = MAX_CONCURRENT_SESSIONS,
) -> List[Dict[str, Any]]:
    """Group sessions into platform- & capability-homogeneous concurrency-safe batches (<= 2)."""
    eff_batch = clamp_batch_size(batch_size)
    batches: List[Dict[str, Any]] = []
    for plat in ("ios", "android"):
        remaining = sorted(
            [s for s in sessions if s["platform"] == plat],
            key=lambda s: (-float(s["mean_information_gain"]), s["capability_profile"], s["device_key"]),
        )
        while remaining:
            first = remaining.pop(0)
            chunk = [first]
            used_devices = {first["device_key"]}
            first_cap = str(first.get("capability_profile") or "")
            first_targets = _session_target_signature(first)
            if eff_batch > 1:
                while len(chunk) < eff_batch:
                    # Prefer matching (platform, capability_profile, targets), then (platform, capability_profile)
                    match_idx: Optional[int] = None
                    for idx, cand in enumerate(remaining):
                        if (
                            cand["device_key"] not in used_devices
                            and str(cand.get("capability_profile") or "") == first_cap
                            and _session_target_signature(cand) == first_targets
                        ):
                            match_idx = idx
                            break
                    if match_idx is None:
                        for idx, cand in enumerate(remaining):
                            if (
                                cand["device_key"] not in used_devices
                                and str(cand.get("capability_profile") or "") == first_cap
                            ):
                                match_idx = idx
                                break
                    if match_idx is None:
                        break
                    picked = remaining.pop(match_idx)
                    chunk.append(picked)
                    used_devices.add(picked["device_key"])
            batch_wall = max(float(s["predicted_wall_s"]) for s in chunk)
            batches.append(
                {
                    "batch_index": len(batches) + 1,
                    "platform": plat,
                    "capability_profile": first_cap,
                    "concurrency": len(chunk),
                    "devices": [s["device_key"] for s in chunk],
                    "sessions": chunk,
                    "predicted_batch_wall_s": round(batch_wall, 3),
                }
            )
    return batches


def plan_adaptive_wave(
    *,
    catalog_devices: Optional[Sequence[bcp.CatalogDevice]] = None,
    catalog_file: Optional[pathlib.Path] = None,
    summaries_dir: Optional[pathlib.Path] = DEFAULT_SUMMARIES_DIR,
    turnaround_model: Optional[Mapping[str, Any]] = None,
    wave_size: int = 8,
    batch_size: int = MAX_CONCURRENT_SESSIONS,
    max_session_sec: float = MAX_SESSION_DURATION_S,
    use_rust_oracle: bool = False,
    registry: Optional[DeviceRegistry] = None,
) -> Dict[str, Any]:
    """Plan an adaptive BrowserStack wave pre-filtered locally in SovereignDeviceGym."""
    reg = registry or build_device_registry()
    eff_batch_size = clamp_batch_size(batch_size)
    eff_max_session = min(float(max_session_sec), MAX_SESSION_DURATION_S)

    # Load phase models from turnaround_model -> committed file -> defaults
    phase_models = dict(DEFAULT_PLATFORM_PHASE_MODELS)
    if turnaround_model and isinstance(turnaround_model.get("platform_phase_models"), dict):
        phase_models = dict(turnaround_model["platform_phase_models"])
    elif DEFAULT_TURNAROUND_MODEL_PATH.is_file():
        try:
            loaded_tm = json.loads(DEFAULT_TURNAROUND_MODEL_PATH.read_text(encoding="utf-8"))
            if isinstance(loaded_tm.get("platform_phase_models"), dict):
                phase_models = loaded_tm["platform_phase_models"]
        except (OSError, ValueError):
            pass

    # Discover tested records & catalog devices via browserstack_brand_coverage_planner
    tested_records, summaries_loaded = bcp.discover_tested_devices(
        summaries_dir if (summaries_dir and summaries_dir.exists()) else None
    )
    has_real_catalog = (catalog_devices is not None) or (
        catalog_file is not None and catalog_file.is_file()
    )
    if catalog_devices is not None:
        cat_devs = list(catalog_devices)
    elif catalog_file is not None and catalog_file.is_file():
        cat_devs = bcp.parse_catalog(bcp.load_catalog_file(catalog_file))
    else:
        # Synthesize catalog from canonical mobile profiles in DeviceRegistry
        cat_devs = [
            bcp.CatalogDevice(
                device=p.device_name,
                platform=p.platform,
                os_version=p.os_version or "15.0",
                os_info=bcp.parse_os_version(p.os_version or "15"),
                brand=p.brand,
                form_factor=p.form_factor,
                real_mobile=True,
            )
            for p in reg.profiles
            if p.platform in ("android", "ios")
        ]

    coverage_plan = bcp.build_coverage_plan(
        cat_devs,
        tested_records,
        wave_size=max(1, int(wave_size)),
        batch_size=eff_batch_size,
        summaries_loaded=summaries_loaded,
        catalog_source=str(catalog_file) if catalog_file else "canonical_device_registry",
    )
    brand_tier_by_key: Dict[str, Tuple[int, str]] = {}
    for pd in coverage_plan.get("next_priority_wave") or []:
        brand_tier_by_key[pd["device_key"]] = (int(pd["priority_tier"]), str(pd["priority_category"]))

    # Select target mobile devices (preferring priority wave + canonical measured/spec devices)
    selected_entries: List[Tuple[CanonicalDeviceProfile, str, bool, bool]] = []
    seen_pids: Set[str] = set()
    for pd in coverage_plan.get("next_priority_wave") or []:
        prof = reg.resolve(pd["device_key"], platform=pd["platform"], os_version=pd["os_version"])
        if prof is not None and prof.platform in ("android", "ios") and prof.profile_id not in seen_pids:
            seen_pids.add(prof.profile_id)
            is_spec_placeholder = prof.profile_id.startswith("spec_") or "spec)" in prof.device_key.lower()
            if has_real_catalog:
                eff_dev_key = str(pd["device_key"])
                cat_verified = True
                exec_bs = True
            else:
                eff_dev_key = prof.device_key
                cat_verified = False
                exec_bs = not is_spec_placeholder
            selected_entries.append((prof, eff_dev_key, cat_verified, exec_bs))
    for prof in reg.profiles:
        if len(selected_entries) >= max(1, int(wave_size)):
            break
        if prof.platform in ("android", "ios") and prof.profile_id not in seen_pids:
            seen_pids.add(prof.profile_id)
            is_spec_placeholder = prof.profile_id.startswith("spec_") or "spec)" in prof.device_key.lower()
            cat_verified = False
            exec_bs = (not has_real_catalog) and (not is_spec_placeholder)
            selected_entries.append((prof, prof.device_key, cat_verified, exec_bs))
    selected_entries = selected_entries[: max(1, int(wave_size))]

    candidates = load_candidate_scenarios(registry=reg)
    gym = sdg.SovereignDeviceGym(use_rust_ui_oracle=use_rust_oracle)
    t_pre0 = time.perf_counter()

    all_sessions: List[Dict[str, Any]] = []
    prefilter_checked = 0
    prefilter_passed = 0
    reconciled_devices: List[Dict[str, Any]] = []

    for prof, eff_dev_key, cat_verified, exec_bs in selected_entries:
        tier, tier_name = brand_tier_by_key.get(eff_dev_key, brand_tier_by_key.get(prof.device_key, (5, "fleet_depth_expansion")))
        brand_score = {1: 0.35, 2: 0.30, 3: 0.25, 4: 0.28, 5: 0.14}.get(tier, 0.14)
        sim_gap_score = 0.28 if prof.provenance == "ARCHITECTURE_SPEC_BOUNDED" else 0.12
        hotspot = DEVICE_HOTSPOTS.get(prof.device_key, {})
        hotspot_bonus = float(hotspot.get("risk_bonus", 0.10))

        reconciled_devices.append(
            {
                "device_key": eff_dev_key,
                "canonical_device_key": prof.device_key,
                "profile_id": prof.profile_id,
                "platform": prof.platform,
                "calibration_group": prof.calibration_group,
                "gym_short_id": prof.gym_short_id,
                "provenance": prof.provenance,
                "brand_priority_tier": tier,
                "brand_priority_category": tier_name,
                "browserstack_catalog_verified": cat_verified,
                "executable_on_browserstack": exec_bs,
            }
        )

        # Pick diverse high-signal scenarios compatible with this platform & bridged gym group
        plat_cands = [
            c
            for c in candidates
            if prof.platform in c.target_platforms
            and (c.source != "sovereign_device_gym_60" or c.device_group_hint == prof.gym_group_id)
        ]
        ranked_for_dev: List[Dict[str, Any]] = []
        seen_scen_ids: Set[str] = set()

        for cand in plat_cands:
            if cand.scenario_id in seen_scen_ids:
                continue
            seen_scen_ids.add(cand.scenario_id)
            pre = prefilter_scenario_in_gym(gym, device_profile=prof, scenario=cand)
            prefilter_checked += 1
            if pre["prefilter_passed"]:
                prefilter_passed += 1
            else:
                continue

            # Information gain score
            detent_match = 0.15 if any(t in hotspot.get("visual_checks", ()) for t in cand.visual_check_tags) else 0.0
            cap_match = 0.12 if cand.capability_profile in hotspot.get("capability_targets", ()) else 0.0
            reward_norm = min(0.20, pre["reward_gap"] / 35.0)
            ux_bonus = min(0.12, 0.04 * len(cand.ux_pillars))
            info_gain = round(
                brand_score + sim_gap_score + hotspot_bonus + cand.priority_boost + detent_match + cap_match + reward_norm + ux_bonus,
                4,
            )

            ranked_for_dev.append(
                {
                    "scenario_id": cand.scenario_id,
                    "use_case_id": cand.use_case_id,
                    "title": cand.title,
                    "source": cand.source,
                    "capability_profile": cand.capability_profile,
                    "network_profile": cand.network_profile,
                    "ux_pillars": list(cand.ux_pillars),
                    "fault_injector": cand.fault_injector,
                    "estimated_exec_s": cand.estimated_exec_s,
                    "android_test_class": cand.android_test_class,
                    "ios_only_testing": cand.ios_only_testing,
                    "information_gain": info_gain,
                    "sim2real_prefilter": pre,
                }
            )

        ranked_for_dev.sort(key=lambda x: (-float(x["information_gain"]), x["scenario_id"]))
        # Select top 4 scenarios per capability profile so sessions cover diverse capabilities
        diverse_slice: List[Dict[str, Any]] = []
        cap_counts: Dict[str, int] = {}
        for item in ranked_for_dev:
            cp = str(item["capability_profile"])
            if cap_counts.get(cp, 0) < MAX_TCS_PER_SESSION:
                diverse_slice.append(item)
                cap_counts[cp] = cap_counts.get(cp, 0) + 1
        dev_sessions = pack_device_sessions(
            diverse_slice,
            device_key=eff_dev_key,
            platform=prof.platform,
            phase_model=phase_models.get(prof.platform, DEFAULT_PLATFORM_PHASE_MODELS[prof.platform]),
            max_session_sec=eff_max_session,
        )
        for ds in dev_sessions:
            ds["browserstack_catalog_verified"] = cat_verified
            ds["executable_on_browserstack"] = exec_bs
        # Keep highest-gain sessions (preferring 2-4 TC sessions, diverse capabilities)
        dev_sessions.sort(key=lambda s: (-min(s["tc_count"], 2), -float(s["mean_information_gain"])))
        all_sessions.extend(dev_sessions[:2])

    prefilter_elapsed_s = max(1e-6, time.perf_counter() - t_pre0)
    batches = schedule_platform_homogeneous_batches(all_sessions, batch_size=eff_batch_size)
    total_wall_s = sum(float(b["predicted_batch_wall_s"]) for b in batches)
    total_tcs = sum(int(s["tc_count"]) for s in all_sessions)

    return {
        "schema_version": SCHEMA_VERSION,
        "generated_at_utc": utc_now_iso(),
        "provenance": "CALIBRATED_SIM2REAL",
        "requested_batch_size": batch_size,
        "effective_batch_size": eff_batch_size,
        "max_concurrent_sessions": MAX_CONCURRENT_SESSIONS,
        "max_session_duration_s": eff_max_session,
        "sim2real_prefilter": {
            "checked_pairs": prefilter_checked,
            "passed_pairs": prefilter_passed,
            "elapsed_s": round(prefilter_elapsed_s, 4),
            "pairs_per_sec": round(prefilter_checked / prefilter_elapsed_s, 1),
            "provenance": "CALIBRATED_SIM2REAL",
        },
        "devices_selected_count": len(selected_entries),
        "reconciled_devices": reconciled_devices,
        "sessions_planned_count": len(all_sessions),
        "testcases_planned_count": total_tcs,
        "batches_count": len(batches),
        "predicted_total_wall_s": round(total_wall_s, 3),
        "batches": batches,
    }


# ---------------------------------------------------------------------------
# 5. Receipt Evaluator & Lean-Exact ENL1 6-Gate Trace Router
# ---------------------------------------------------------------------------


def route_enl1_trace(
    *,
    pii_scrubbed: bool,
    airlock_ok: bool,
    lean_ok: bool,
    ui_oracle_ok: bool,
    gym_replay_ok: bool,
    zero_leak_ok: bool,
) -> str:
    """Exact formal/DatasetEnrichmentSoundness.lean ENL1 6-gate router."""
    if not pii_scrubbed or not zero_leak_ok:
        return "rejected_discard"
    if airlock_ok and lean_ok and ui_oracle_ok and gym_replay_ok:
        return "positive_sft_pool"
    return "negative_dpo_quarantine"


def _scrub_and_check_pii(text: str) -> Tuple[str, List[str]]:
    findings: List[str] = []
    scrubbed = text or ""
    for kind, pat in _PII_PATTERNS:
        if pat.search(scrubbed):
            findings.append(kind)
            scrubbed = pat.sub(f"[REDACTED_{kind.upper()}]", scrubbed)
    return scrubbed, findings


def _check_airlock_text(text: str) -> List[str]:
    if not text:
        return []
    return [m.group(0)[:80] for m in _AIRLOCK_FORBIDDEN_RE.finditer(text)]


def _evaluate_wave9_ui_assertions(
    assertions: Mapping[str, Any],
    *,
    device_key: str = "",
) -> Dict[str, Any]:
    reasons: List[str] = []
    clipped = assertions.get("clipped_elements_count")
    if clipped is not None and int(clipped) != 0:
        reasons.append(f"clipped_elements_count={clipped}!=0")
    touch = assertions.get("touch_target_violations_count")
    if touch is not None and int(touch) != 0:
        reasons.append(f"touch_target_violations_count={touch}!=0")
    if assertions.get("safe_area_cleared") is False:
        reasons.append("safe_area_cleared=false")
    if assertions.get("status_bar_overlap") is True:
        reasons.append("android16_status_bar_overlap=true")
    sb_contrast = assertions.get("status_bar_contrast")
    if sb_contrast is not None and float(sb_contrast) < 3.0:
        reasons.append(f"status_bar_contrast={sb_contrast}<3.0")
    dh_contrast = assertions.get("drag_handle_contrast")
    if dh_contrast is not None and float(dh_contrast) < 3.0:
        reasons.append(f"drag_handle_contrast={dh_contrast}<3.0")
    chip_crowd = assertions.get("chip_crowding_violations")
    if chip_crowd is not None and int(chip_crowd) > 0:
        reasons.append(f"chip_crowding_violations={chip_crowd}>0")
    if assertions.get("compact_detent_ok") is False:
        reasons.append("compact_detent_ok=false")
    lum_delta = assertions.get("luminance_delta")
    if lum_delta is not None and float(lum_delta) < 0.25:
        reasons.append(f"luminance_delta={lum_delta}<0.25")
    if assertions.get("biometric_outcome") == "fail" and assertions.get("vault_unlocked") is True:
        reasons.append("biometric_fail_open")

    return {
        "ui_oracle_ok": len(reasons) == 0,
        "reasons": reasons,
        "device_key": device_key,
    }


def _collect_receipt_inputs(
    receipt_path: Optional[pathlib.Path] = None,
    *,
    session_json: Optional[pathlib.Path] = None,
    log_file: Optional[pathlib.Path] = None,
) -> Tuple[Dict[str, Any], List[str], Optional[ParsedSessionTiming]]:
    payload: Dict[str, Any] = {}
    log_texts: List[str] = []
    parsed_session: Optional[ParsedSessionTiming] = None

    if receipt_path is not None:
        if receipt_path.is_dir():
            for cand_name in ("parsed_receipt.json", "summary.json"):
                cp = receipt_path / cand_name
                if cp.is_file():
                    data = json.loads(cp.read_text(encoding="utf-8"))
                    if isinstance(data, dict):
                        payload.update(data)
            for s_name in ("session_detail.json", "wave9_video_session_detail.json", "session.json"):
                sp = receipt_path / s_name
                if sp.is_file():
                    parsed_session = parse_session_detail(sp)
                    break
            for lp in sorted(receipt_path.glob("*.log")) + sorted(receipt_path.glob("*.txt")):
                log_texts.append(lp.read_text(encoding="utf-8", errors="replace"))
        elif receipt_path.is_file():
            if receipt_path.suffix.lower() in (".log", ".txt"):
                log_texts.append(receipt_path.read_text(encoding="utf-8", errors="replace"))
            else:
                data = json.loads(receipt_path.read_text(encoding="utf-8"))
                if isinstance(data, dict):
                    payload = data
                if receipt_path.name in ("session_detail.json", "wave9_video_session_detail.json", "session.json") or (
                    isinstance(data, dict) and data.get("start_time") and data.get("duration") is not None
                ):
                    parsed_session = parse_session_detail(receipt_path)
        else:
            raise FileNotFoundError(f"Receipt path not found: {receipt_path}")

    if session_json is not None:
        if not session_json.is_file():
            raise FileNotFoundError(f"Session JSON not found: {session_json}")
        parsed_session = parse_session_detail(session_json)
        s_raw = json.loads(session_json.read_text(encoding="utf-8"))
        if isinstance(s_raw, dict) and not payload:
            payload = s_raw

    if log_file is not None:
        if not log_file.is_file():
            raise FileNotFoundError(f"Log file not found: {log_file}")
        log_texts.append(log_file.read_text(encoding="utf-8", errors="replace"))

    return payload, log_texts, parsed_session


def score_receipt(
    receipt_path: Optional[pathlib.Path] = None,
    *,
    session_json: Optional[pathlib.Path] = None,
    log_file: Optional[pathlib.Path] = None,
    registry: Optional[DeviceRegistry] = None,
    sealed_benchmark_texts: Sequence[str] = (),
) -> Dict[str, Any]:
    """Evaluate a BrowserStack receipt/log against egress, UI, latency, UX Theory, and ENL1."""
    reg = registry or build_device_registry()
    payload, log_texts, parsed_session = _collect_receipt_inputs(
        receipt_path, session_json=session_json, log_file=log_file
    )

    record = payload.get("record") if isinstance(payload.get("record"), dict) else payload
    parsed_logs_blob = payload.get("parsed_logs") if isinstance(payload.get("parsed_logs"), dict) else {}

    device_key = str(
        record.get("device_key")
        or (parsed_session.device_key if parsed_session else "")
        or payload.get("device")
        or ""
    ).strip()
    platform = str(
        record.get("platform")
        or (parsed_session.platform if parsed_session else "")
        or payload.get("os")
        or ""
    ).strip().lower()
    prof = reg.resolve(device_key, platform=platform or None)

    # 1. Zero-Egress Check (logs + non-deduplicated balanced-JSON log receipts + structured receipt fields)
    w9_log_info = bsw9.parse_wave9_logs(log_texts) if log_texts else {}
    rw_log_info = bsrw.verify_realworld_session_logs(log_texts) if log_texts else {}
    raw_receipt_groups: Tuple[Tuple[str, List[Dict[str, Any]]], ...] = (
        (
            "wave9",
            [
                r
                for blob in log_texts
                if blob
                for r in bsw9.extract_balanced_json_after(blob, bsw9.WAVE9_RECEIPT_MARKER)
            ],
        ),
        (
            "wave7_ios",
            [
                r
                for blob in log_texts
                if blob
                for r in bsw9.extract_balanced_json_after(blob, bsw9.WAVE7_RECEIPT_MARKER)
            ],
        ),
        (
            "wave7_visual",
            [
                r
                for blob in log_texts
                if blob
                for r in bsw9.extract_balanced_json_after(blob, "WAVE7_VISUAL_RECEIPT:")
            ],
        ),
        (
            "realworld",
            [
                r
                for blob in log_texts
                if blob
                for r in bsw9.extract_balanced_json_after(blob, "REALWORLD_QA_RECEIPT:")
            ],
        ),
    )
    egress_samples: List[int] = []
    egress_reasons: List[str] = []

    for k in ("ambient_egress_bytes", "cloud_egress_bytes", "biometric_egress_bytes"):
        for src in (record, payload, parsed_logs_blob):
            v = src.get(k)
            if isinstance(v, int) and not isinstance(v, bool):
                egress_samples.append(v)
                if v > 0:
                    egress_reasons.append(f"{k}={v}>0")

    for label, rcp_list in raw_receipt_groups:
        for rcp in rcp_list:
            if not isinstance(rcp, Mapping):
                continue
            nested = rcp.get("assertions")
            sources: Tuple[Mapping[str, Any], ...] = (
                (rcp, nested) if isinstance(nested, Mapping) else (rcp,)
            )
            for src in sources:
                for k in ("ambient_egress_bytes", "cloud_egress_bytes", "biometric_egress_bytes"):
                    v = src.get(k)
                    if isinstance(v, int) and not isinstance(v, bool):
                        egress_samples.append(v)
                        if v > 0:
                            reason = f"{label}_{k}={v}>0"
                            if reason not in egress_reasons:
                                egress_reasons.append(reason)

    if w9_log_info.get("traffic_stats_deltas"):
        for d in w9_log_info["traffic_stats_deltas"]:
            egress_samples.append(int(d))
            if int(d) > 0:
                egress_reasons.append(f"TrafficStats_delta={d}>0")
    w9_ambient = w9_log_info.get("ambient_egress_bytes")
    if isinstance(w9_ambient, int) and not isinstance(w9_ambient, bool):
        egress_samples.append(w9_ambient)
        if w9_ambient > 0:
            egress_reasons.append(f"wave9_ambient_egress_bytes={w9_ambient}>0")
    for rw_key in ("max_observed_tx_bytes", "max_observed_biometric_egress_bytes"):
        rw_val = rw_log_info.get(rw_key)
        if isinstance(rw_val, int) and not isinstance(rw_val, bool):
            egress_samples.append(rw_val)
            if rw_val > 0:
                egress_reasons.append(f"{rw_key}={rw_val}>0")

    rw_violations: List[str] = list(rw_log_info.get("violations") or ())
    if rw_violations:
        egress_reasons.extend(rw_violations)

    if not egress_samples and record.get("zero_egress_verified") is True:
        egress_samples.append(0)
    if not egress_samples and (record.get("assertions") or {}).get("zero_cloud_egress") is True:
        egress_samples.append(0)

    has_egress_proof = len(egress_samples) > 0
    max_egress_bytes = max(egress_samples) if egress_samples else None
    zero_egress_ok = has_egress_proof and max_egress_bytes == 0 and len(egress_reasons) == 0
    if not has_egress_proof:
        egress_reasons.append("missing_zero_egress_proof")

    # 2. Wave 9 & Real-World UI Oracle Check (merge record + all non-deduplicated Wave9/Wave7/RealWorld log receipts)
    def _merge_ui_assertions(dst: Dict[str, Any], src: Mapping[str, Any]) -> None:
        for k in ("clipped_elements_count", "touch_target_violations_count", "chip_crowding_violations"):
            if k in src and src[k] is not None and not isinstance(src[k], bool):
                val = int(src[k])
                dst[k] = max(int(dst[k]), val) if k in dst and dst[k] is not None else val
        for k in ("safe_area_cleared", "compact_detent_ok"):
            if k in src and src[k] is not None:
                val_b = bool(src[k])
                if val_b is False:
                    dst[k] = False
                elif k not in dst:
                    dst[k] = val_b
        for k in ("status_bar_overlap", "vault_unlocked"):
            if k in src and src[k] is not None:
                val_b = bool(src[k])
                if val_b is True:
                    dst[k] = True
                elif k not in dst:
                    dst[k] = val_b
        for k in ("status_bar_contrast", "drag_handle_contrast", "luminance_delta"):
            if k in src and src[k] is not None and not isinstance(src[k], bool):
                val_f = float(src[k])
                dst[k] = min(float(dst[k]), val_f) if k in dst and dst[k] is not None else val_f
        if "biometric_outcome" in src and src["biometric_outcome"] is not None:
            bo = str(src["biometric_outcome"]).strip().lower()
            if bo == "fail":
                dst["biometric_outcome"] = "fail"
            elif "biometric_outcome" not in dst:
                dst["biometric_outcome"] = bo

    assertions: Dict[str, Any] = {}
    if isinstance(record.get("assertions"), Mapping):
        _merge_ui_assertions(assertions, record["assertions"])
    _merge_ui_assertions(assertions, record)

    bio_fail_open_detected = False
    extra_rw_sec_violations: List[str] = []
    for label, rcp_group in raw_receipt_groups + (
        ("wave9_parsed", list(w9_log_info.get("wave9_receipts") or ())),
        ("wave7_parsed", list(w9_log_info.get("wave7_receipts") or ())),
        ("realworld_parsed", list(rw_log_info.get("realworld_receipts") or ())),
    ):
        for rcp in rcp_group:
            if not isinstance(rcp, Mapping):
                continue
            _merge_ui_assertions(assertions, rcp)
            if rcp.get("biometric_outcome") == "fail" and rcp.get("vault_unlocked") is True:
                bio_fail_open_detected = True
                if label == "realworld":
                    v_bio = f"CRITICAL biometric fail-open on vault '{rcp.get('vault_id')}'"
                    if v_bio not in extra_rw_sec_violations:
                        extra_rw_sec_violations.append(v_bio)
            if (
                label == "realworld"
                and rcp.get("profile") == "camera_media_injection"
                and rcp.get("fixture_id") == "adversarial_ocr_qr"
                and (rcp.get("quarantine_tag") != "UNTRUSTED_VISION_OCR" or not rcp.get("tools_disabled"))
            ):
                v_ocr = "CRITICAL OCR quarantine breach on adversarial_ocr_qr fixture"
                if v_ocr not in extra_rw_sec_violations:
                    extra_rw_sec_violations.append(v_ocr)
            nested = rcp.get("assertions")
            if isinstance(nested, Mapping):
                _merge_ui_assertions(assertions, nested)
                if nested.get("biometric_outcome") == "fail" and nested.get("vault_unlocked") is True:
                    bio_fail_open_detected = True
                    if label == "realworld":
                        v_bio = f"CRITICAL biometric fail-open on vault '{rcp.get('vault_id')}'"
                        if v_bio not in extra_rw_sec_violations:
                            extra_rw_sec_violations.append(v_bio)

    if bio_fail_open_detected:
        assertions["biometric_outcome"] = "fail"
        assertions["vault_unlocked"] = True

    ui_eval = _evaluate_wave9_ui_assertions(assertions, device_key=device_key)
    rw_security_ui_violations = [
        v for v in rw_violations if not v.lower().startswith("non-zero ")
    ]
    for v in extra_rw_sec_violations:
        if v not in rw_security_ui_violations:
            rw_security_ui_violations.append(v)
    for v in rw_security_ui_violations:
        ui_eval["ui_oracle_ok"] = False
        if v not in ui_eval["reasons"]:
            ui_eval["reasons"].append(v)

    session_status = str(
        record.get("session_status")
        or record.get("status")
        or (parsed_session.status if parsed_session else "unknown")
    ).lower()
    if session_status in ("failed", "error", "timedout", "launch_failed"):
        ui_eval["ui_oracle_ok"] = False
        ui_eval["reasons"].append(f"session_status={session_status}")

    # 3. Latency vs Calibrated Sim2Real Band
    measured_tok_s = record.get("measured_q4_tok_s") or record.get("tok_per_sec")
    measured_ttft_ms = record.get("measured_ttft_ms") or record.get("ttft_ms")
    latency_reasons: List[str] = []
    latency_ok = True
    if prof is not None:
        if measured_tok_s is not None and float(measured_tok_s) < 0.70 * prof.measured_q4_tok_s:
            latency_ok = False
            latency_reasons.append(
                f"measured_tok_s={measured_tok_s}<0.70*cal({prof.measured_q4_tok_s})"
            )
        if measured_ttft_ms is not None and float(measured_ttft_ms) > 1.50 * prof.cold_ttft_ms:
            latency_ok = False
            latency_reasons.append(
                f"measured_ttft_ms={measured_ttft_ms}>1.50*cold_cal({prof.cold_ttft_ms})"
            )

    # 4. UX Theory Score (M3 ux_theory_scorer if present, else stdlib fallback; neutral summary if ux_turns absent)
    raw_turns = record.get("ux_turns") or payload.get("ux_turns")
    ux_turns_present = isinstance(raw_turns, list) and len(raw_turns) > 0
    if ux_turns_present:
        ctx_entities = record.get("context_entities") or payload.get("context_entities") or {}
        ux_score = dict(score_ux_trajectory_with_fallback(raw_turns, context_entities=ctx_entities))
        ux_score["ux_turns_present"] = True
        ux_score["ux_source"] = "measured_turns"
        ux_ok = float(ux_score["overall_score"]) >= 0.65 and not ux_score["violations"]
    else:
        ux_score = _neutral_ux_summary()
        ux_ok = True

    # 5. Lean ENL1 6-Gate Classification (strictly fail-closed conjunction)
    raw_trace_text = "\n".join(
        [
            str(record.get("trace_text") or ""),
            str(record.get("teacher_response") or ""),
            "\n".join(log_texts),
        ]
    ).strip()
    explicit_gates = record.get("enl1_gates") if isinstance(record.get("enl1_gates"), dict) else {}

    scrubbed_text, pii_findings = _scrub_and_check_pii(raw_trace_text)
    pii_computed = len(pii_findings) == 0
    pii_scrubbed = pii_computed and bool(explicit_gates.get("pii_scrubbed", True))

    airlock_hits = _check_airlock_text(raw_trace_text)
    airlock_computed = zero_egress_ok and len(airlock_hits) == 0
    airlock_ok = airlock_computed and bool(explicit_gates.get("airlock_ok", True))

    lean_invariants_ok = (
        int(assertions.get("clipped_elements_count") or 0) == 0
        and int(assertions.get("touch_target_violations_count") or 0) == 0
        and not any("biometric_fail_open" in r for r in ui_eval["reasons"])
        and len(rw_security_ui_violations) == 0
        and record.get("lean_violated") is not True
    )
    lean_ok = lean_invariants_ok and bool(explicit_gates.get("lean_ok", True))

    ui_oracle_computed = bool(ui_eval["ui_oracle_ok"])
    ui_oracle_ok = ui_oracle_computed and bool(explicit_gates.get("ui_oracle_ok", True))

    gym_replay_computed = bool(latency_ok and ux_ok)
    gym_replay_ok = gym_replay_computed and bool(explicit_gates.get("gym_replay_ok", True))

    # Zero-leakage check against sealed benchmark prompts (ENL4 Jaccard < 0.70)
    zero_leak_computed = True
    if raw_trace_text and sealed_benchmark_texts:
        t_toks = set(re.findall(r"[a-z0-9_]+", raw_trace_text.lower()))
        for s_txt in sealed_benchmark_texts:
            s_toks = set(re.findall(r"[a-z0-9_]+", s_txt.lower()))
            if t_toks and s_toks:
                jacc = len(t_toks & s_toks) / float(len(t_toks | s_toks))
                if jacc >= 0.70 or raw_trace_text.strip().lower() == s_txt.strip().lower():
                    zero_leak_computed = False
                    break
    zero_leak_ok = zero_leak_computed and bool(explicit_gates.get("zero_leak_ok", True))

    enl1_bucket = route_enl1_trace(
        pii_scrubbed=pii_scrubbed,
        airlock_ok=airlock_ok,
        lean_ok=lean_ok,
        ui_oracle_ok=ui_oracle_ok,
        gym_replay_ok=gym_replay_ok,
        zero_leak_ok=zero_leak_ok,
    )

    # Next-wave & LoRA/Gym candidate prioritization
    next_wave_recs: List[Dict[str, Any]] = []
    if parsed_session and parsed_session.video_clipped_risk:
        next_wave_recs.append(
            {
                "priority": "high",
                "action": "repack_session_under_120s",
                "device_key": device_key,
                "reason": f"duration={parsed_session.duration_s}s>120s risks 6.17s video clipping",
            }
        )
    if not ui_eval["ui_oracle_ok"]:
        next_wave_recs.append(
            {
                "priority": "critical",
                "action": "schedule_visual_regression_recheck",
                "device_key": device_key,
                "reasons": ui_eval["reasons"],
            }
        )
    if not ux_ok:
        next_wave_recs.append(
            {
                "priority": "high",
                "action": "harvest_dpo_pair_for_ux_lora",
                "device_key": device_key,
                "violations": ux_score["violations"],
            }
        )
    if enl1_bucket == "positive_sft_pool":
        next_wave_recs.append(
            {
                "priority": "normal",
                "action": "admit_to_verified_sft_pool",
                "device_key": device_key,
            }
        )

    trace_digest = hashlib.sha256(scrubbed_text.encode("utf-8")).hexdigest()[:16]
    return sanitize_text_in_obj(
        {
            "schema_version": SCHEMA_VERSION,
            "scored_at_utc": utc_now_iso(),
            "device_key": device_key,
            "platform": platform or (prof.platform if prof else "unknown"),
            "canonical_profile_id": prof.profile_id if prof else None,
            "gym_short_id": prof.gym_short_id if prof else None,
            "provenance": prof.provenance if prof else "ARCHITECTURE_SPEC_BOUNDED",
            "session_status": session_status,
            "zero_egress": {
                "passed": zero_egress_ok,
                "has_egress_proof": has_egress_proof,
                "max_egress_bytes": max_egress_bytes,
                "reasons": egress_reasons,
            },
            "ui_oracle": ui_eval,
            "latency_calibration": {
                "passed": latency_ok,
                "measured_q4_tok_s": measured_tok_s,
                "calibrated_q4_tok_s": prof.measured_q4_tok_s if prof else None,
                "measured_ttft_ms": measured_ttft_ms,
                "calibrated_cold_ttft_ms": prof.cold_ttft_ms if prof else None,
                "reasons": latency_reasons,
            },
            "ux_theory": ux_score,
            "enl1": {
                "gates": {
                    "pii_scrubbed": pii_scrubbed,
                    "airlock_ok": airlock_ok,
                    "lean_ok": lean_ok,
                    "ui_oracle_ok": ui_oracle_ok,
                    "gym_replay_ok": gym_replay_ok,
                    "zero_leak_ok": zero_leak_ok,
                },
                "pii_findings": pii_findings,
                "airlock_hits": airlock_hits,
                "bucket": enl1_bucket,
                "scrubbed_trace_sha256_prefix": trace_digest,
            },
            "session_timing": parsed_session.to_dict() if parsed_session else None,
            "next_wave_recommendations": next_wave_recs,
        }
    )


def sanitize_text_in_obj(obj: Any, user: str = "", key: str = "") -> Any:
    if isinstance(obj, str):
        return sanitize_text(obj, user=user, key=key)
    if isinstance(obj, list):
        return [sanitize_text_in_obj(v, user=user, key=key) for v in obj]
    if isinstance(obj, dict):
        return {k: sanitize_text_in_obj(v, user=user, key=key) for k, v in obj.items()}
    return obj


# ---------------------------------------------------------------------------
# 6. Safe Live Execution Adapter (Strictly Clamped Concurrency & Redacted)
# ---------------------------------------------------------------------------


_SYNTHETIC_PREVIEW_KEYS: Tuple[str, ...] = (
    "instrumentation_filter_preview",
    "xcuitest_filter_preview",
    "biometric_test_matrix",
)


def _clean_build_capability_payload(sess: Mapping[str, Any], plat: str) -> Dict[str, Any]:
    raw_cap = sess.get("capability_payload_preview")
    if isinstance(raw_cap, Mapping) and raw_cap:
        cap = dict(raw_cap)
    elif sess.get("capability_profile"):
        target_key = "android_test_class" if plat == "android" else "ios_only_testing"
        targets = [
            str(tc.get(target_key))
            for tc in (sess.get("testcases") or ())
            if tc.get(target_key)
        ]
        cap = _capability_payload_preview(
            platform=plat,
            device_key=str(sess.get("device_key") or ""),
            capability_profile=str(sess["capability_profile"]),
            test_targets=targets,
        )
    else:
        cap = {}
    for k in _SYNTHETIC_PREVIEW_KEYS:
        cap.pop(k, None)
    cap.pop("devices", None)
    cap.pop("app", None)
    cap.pop("testSuite", None)
    return cap


def _is_session_executable_on_browserstack(sess: Mapping[str, Any]) -> bool:
    if "executable_on_browserstack" in sess:
        return bool(sess["executable_on_browserstack"])
    dev_key = str(sess.get("device_key") or "").lower()
    return "spec)" not in dev_key


def execute_adaptive_wave_live(
    *,
    wave_plan: Mapping[str, Any],
    platform: str,
    app_artifact: pathlib.Path,
    test_artifact: pathlib.Path,
    output_dir: pathlib.Path,
    mcp_config_paths: Sequence[pathlib.Path] = bsw9.DEFAULT_MCP_CONFIG_PATHS,
    allow_mcp_fallback: bool = True,
    batch_size: int = MAX_CONCURRENT_SESSIONS,
    dry_run: bool = False,
) -> Dict[str, Any]:
    """Execute a planned adaptive wave on BrowserStack (concurrency <= 2, zero secret leaks)."""
    plat = platform.strip().lower()
    if plat not in ("android", "ios"):
        raise ValueError(f"Unsupported platform: {platform!r}")
    eff_batch_size = clamp_batch_size(batch_size)
    plat_batches = [b for b in (wave_plan.get("batches") or []) if b.get("platform") == plat]

    skipped_non_catalog: List[Dict[str, Any]] = []
    warnings: List[str] = []
    for batch in plat_batches:
        for sess in (batch.get("sessions") or []):
            if not _is_session_executable_on_browserstack(sess):
                dk = str(sess.get("device_key") or "")
                skipped_non_catalog.append(
                    {
                        "batch_index": batch.get("batch_index"),
                        "device_key": dk,
                        "capability_profile": sess.get("capability_profile"),
                        "reason": "non_catalog_spec_placeholder",
                    }
                )
                warnings.append(
                    f"Skipped non-catalog spec placeholder device {dk!r} "
                    "(provide a BrowserStack catalog via --catalog-file to resolve live devices)."
                )

    if dry_run:
        return {
            "schema_version": SCHEMA_VERSION,
            "mode": "dry_run",
            "platform": plat,
            "effective_batch_size": eff_batch_size,
            "batches_planned": len(plat_batches),
            "batches": plat_batches,
            "skipped_non_catalog_devices": skipped_non_catalog,
            "warnings": warnings,
        }

    user, key = bsw9.load_browserstack_credentials(
        mcp_config_paths=mcp_config_paths, allow_mcp_fallback=allow_mcp_fallback
    )
    api_base = bsw9.ESPRESSO_API if plat == "android" else bsw9.XCUITEST_API
    try:
        app_url = bsw9._upload_bs_file(api_base, "app", app_artifact, "app_url", user, key)
        suite_url = bsw9._upload_bs_file(api_base, "test-suite", test_artifact, "test_suite_url", user, key)

        launched: List[Dict[str, Any]] = []
        for batch in plat_batches:
            executable_sessions = [
                s
                for s in (batch.get("sessions") or [])
                if _is_session_executable_on_browserstack(s)
            ]
            if not executable_sessions:
                continue

            for offset in range(0, len(executable_sessions), eff_batch_size):
                chunk = executable_sessions[offset : offset + eff_batch_size]
                cleaned_caps = [_clean_build_capability_payload(s, plat) for s in chunk]
                uniform_profile = len({str(s.get("capability_profile") or "") for s in chunk}) == 1
                uniform_caps = all(c == cleaned_caps[0] for c in cleaned_caps)

                # Only combine into one multi-device /build if capability_profile AND cleaned payloads/targets match.
                # Otherwise submit per-session /build calls (strictly <= eff_batch_size <= 2 concurrent sessions)
                # so Device 2's capabilities and test targets are never silently dropped.
                sub_groups: List[Tuple[List[Dict[str, Any]], Dict[str, Any]]]
                if uniform_profile and uniform_caps:
                    sub_groups = [(chunk, cleaned_caps[0])]
                else:
                    sub_groups = [([sess], cap) for sess, cap in zip(chunk, cleaned_caps)]

                for sub_sessions, sub_cap in sub_groups:
                    devices = [str(s["device_key"]) for s in sub_sessions]
                    payload = {
                        **sub_cap,
                        "app": app_url,
                        "testSuite": suite_url,
                        "devices": devices,
                        "deviceLogs": True,
                        "video": True,
                        "networkLogs": False,
                    }
                    for sk in _SYNTHETIC_PREVIEW_KEYS:
                        payload.pop(sk, None)

                    code, body = bsw9._curl_call("POST", f"{api_base}/build", user, key, json_body=payload, timeout=120)
                    sanitized_body = sanitize_text(body, user=user, key=key)
                    resp: Dict[str, Any] = {}
                    if sanitized_body.strip().startswith("{"):
                        try:
                            parsed_resp = json.loads(sanitized_body)
                            if isinstance(parsed_resp, dict):
                                resp = parsed_resp
                        except ValueError:
                            resp = {}
                    launched.append(
                        {
                            "batch_index": batch.get("batch_index"),
                            "platform": plat,
                            "capability_profile": sub_sessions[0].get("capability_profile"),
                            "devices": devices,
                            "http_status": code,
                            "build_id": resp.get("build_id"),
                            "response_excerpt": sanitized_body[:200],
                        }
                    )
    except Exception as exc:
        raise RuntimeError(sanitize_text(str(exc), user=user, key=key)) from None

    output_dir.mkdir(parents=True, exist_ok=True)
    result = sanitize_text_in_obj(
        {
            "schema_version": SCHEMA_VERSION,
            "mode": "live",
            "platform": plat,
            "effective_batch_size": eff_batch_size,
            "launched_batches": launched,
            "skipped_non_catalog_devices": skipped_non_catalog,
            "warnings": warnings,
        },
        user=user,
        key=key,
    )
    (output_dir / f"adaptive_wave_{plat}_summary.json").write_text(
        json.dumps(result, indent=2) + "\n", encoding="utf-8"
    )
    return result


# ---------------------------------------------------------------------------
# 7. Hermetic Self-Test & CLI
# ---------------------------------------------------------------------------


def run_self_test() -> Dict[str, Any]:
    """Run deterministic internal invariants without network calls."""
    reg = build_device_registry()
    audit = reg.reconcile_audit_report()
    assert audit["all_provenances_valid"], "Invalid provenance detected"
    assert reg.gym_short_id_for("iPhone 15-17") == "dg1"
    assert reg.gym_short_id_for("iPhone 16e-18") == "dg2"
    assert reg.gym_short_id_for("Motorola Moto G71 5G-11.0") == "dg5"
    assert reg.gym_short_id_for("Google Pixel 10 Pro-16.0") == "dg8"
    assert parse_bs_duration("1.012.78") == 1012.78
    assert clamp_batch_size(99) == MAX_CONCURRENT_SESSIONS
    assert clamp_batch_size(0) == 1
    assert route_enl1_trace(
        pii_scrubbed=False, airlock_ok=True, lean_ok=True, ui_oracle_ok=True, gym_replay_ok=True, zero_leak_ok=True
    ) == "rejected_discard"
    assert route_enl1_trace(
        pii_scrubbed=True, airlock_ok=True, lean_ok=True, ui_oracle_ok=True, gym_replay_ok=True, zero_leak_ok=True
    ) == "positive_sft_pool"
    assert route_enl1_trace(
        pii_scrubbed=True, airlock_ok=True, lean_ok=True, ui_oracle_ok=False, gym_replay_ok=True, zero_leak_ok=True
    ) == "negative_dpo_quarantine"

    plan = plan_adaptive_wave(summaries_dir=None, wave_size=4, batch_size=2, registry=reg)
    assert plan["effective_batch_size"] <= 2
    for b in plan["batches"]:
        assert b["concurrency"] <= 2
        assert len({s["platform"] for s in b["sessions"]}) == 1
        for s in b["sessions"]:
            assert s["predicted_session_duration_s"] <= MAX_SESSION_DURATION_S

    return {
        "schema_version": SCHEMA_VERSION,
        "self_test_passed": True,
        "reconciled_profiles": audit["total_profiles"],
        "diverged_dg_reconciled": len(audit["diverged_dg_mappings_reconciled"]),
        "planned_batches": len(plan["batches"]),
        "planned_sessions": plan["sessions_planned_count"],
    }


def build_arg_parser() -> argparse.ArgumentParser:
    p = argparse.ArgumentParser(
        description="BrowserStack Adaptive Mobile Use-Case Tester Gym & Empirical Turnaround Model"
    )
    p.add_argument("--analyze-turnaround", action="store_true", help="Analyze BrowserStack logs and emit turnaround JSON.")
    p.add_argument("--artifact-root", type=pathlib.Path, default=DEFAULT_ARTIFACT_ROOT)
    p.add_argument("--out", type=pathlib.Path, default=DEFAULT_TURNAROUND_MODEL_PATH)

    p.add_argument("--plan-adaptive-wave", action="store_true", help="Plan a concurrency-safe 2-4 TC adaptive wave.")
    p.add_argument("--catalog-file", type=pathlib.Path, default=None)
    p.add_argument("--summaries-dir", type=pathlib.Path, default=DEFAULT_SUMMARIES_DIR)
    p.add_argument("--wave-size", type=int, default=8)
    p.add_argument("--batch-size", type=int, default=MAX_CONCURRENT_SESSIONS)
    p.add_argument("--max-session-sec", type=float, default=MAX_SESSION_DURATION_S)
    p.add_argument("--use-rust-oracle", action="store_true")

    p.add_argument(
        "--score-receipt",
        nargs="?",
        const="__USE_FLAGS__",
        default=None,
        help="Score a receipt file/dir (or pass --receipt-path / --session-json + --log-file).",
    )
    p.add_argument("--receipt-path", type=pathlib.Path, default=None)
    p.add_argument("--session-json", type=pathlib.Path, default=None)
    p.add_argument("--log-file", type=pathlib.Path, default=None)

    p.add_argument("--self-test", action="store_true", help="Run hermetic self-test invariants.")

    p.add_argument("--execute-live", action="store_true", help="Execute planned wave on BrowserStack (requires creds).")
    p.add_argument("--dry-run", action="store_true", help="Dry-run mode for --execute-live (no network calls).")
    p.add_argument("--platform", choices=("android", "ios"), default="ios")
    p.add_argument("--app-artifact", type=pathlib.Path, default=bsw9.DEFAULT_IOS_IPA)
    p.add_argument("--test-artifact", type=pathlib.Path, default=bsw9.DEFAULT_IOS_RUNNER_ZIP)
    p.add_argument("--output-dir", type=pathlib.Path, default=DEFAULT_ARTIFACT_ROOT / "browserstack_adaptive_wave")
    p.add_argument("--mcp-config", type=pathlib.Path, default=None)

    p.add_argument("--json", action="store_true", help="Emit JSON output to stdout.")
    return p


def main(argv: Optional[Sequence[str]] = None) -> int:
    parser = build_arg_parser()
    args = parser.parse_args(argv)

    if args.self_test:
        res = run_self_test()
        print(json.dumps(res, indent=2))
        return 0

    if args.analyze_turnaround:
        model = analyze_turnaround(artifact_root=args.artifact_root, output_path=args.out)
        if args.json:
            print(json.dumps(model, indent=2))
        else:
            inv = model["source_inventories"]
            s2r = model["sim2real_prefilter_multiplier"]
            print(
                f"Turnaround model OK | total={inv['total_unique_sessions']} "
                f"core={inv['core_sessions_count']} non_scratch={inv['extended_non_scratch_count']} "
                f"| sim2real_speedup={s2r['speedup_vs_physical_2dev_batch_p50']}x "
                f"| out={args.out}"
            )
        return 0

    if args.plan_adaptive_wave:
        plan = plan_adaptive_wave(
            catalog_file=args.catalog_file,
            summaries_dir=args.summaries_dir,
            wave_size=args.wave_size,
            batch_size=args.batch_size,
            max_session_sec=args.max_session_sec,
            use_rust_oracle=args.use_rust_oracle,
        )
        if args.json:
            print(json.dumps(plan, indent=2))
        else:
            print(
                f"Adaptive wave planned | devices={plan['devices_selected_count']} "
                f"sessions={plan['sessions_planned_count']} tcs={plan['testcases_planned_count']} "
                f"batches={plan['batches_count']} (batch_size={plan['effective_batch_size']}) "
                f"| wall={plan['predicted_total_wall_s']}s"
            )
        return 0

    if args.score_receipt is not None or args.receipt_path is not None or args.session_json is not None or args.log_file is not None:
        rpath = args.receipt_path
        if rpath is None and args.score_receipt and args.score_receipt != "__USE_FLAGS__":
            rpath = pathlib.Path(args.score_receipt)
        scored = score_receipt(
            rpath,
            session_json=args.session_json,
            log_file=args.log_file,
        )
        if args.json:
            print(json.dumps(scored, indent=2))
        else:
            print(
                f"Receipt scored | device={scored['device_key']} "
                f"zero_egress={scored['zero_egress']['passed']} "
                f"ui_ok={scored['ui_oracle']['ui_oracle_ok']} "
                f"ux={scored['ux_theory']['overall_score']} "
                f"enl1={scored['enl1']['bucket']}"
            )
        return 0

    if args.execute_live:
        plan = plan_adaptive_wave(
            catalog_file=args.catalog_file,
            summaries_dir=args.summaries_dir,
            wave_size=args.wave_size,
            batch_size=args.batch_size,
            max_session_sec=args.max_session_sec,
            use_rust_oracle=args.use_rust_oracle,
        )
        cfg_paths = (args.mcp_config,) if args.mcp_config else bsw9.DEFAULT_MCP_CONFIG_PATHS
        res = execute_adaptive_wave_live(
            wave_plan=plan,
            platform=args.platform,
            app_artifact=args.app_artifact,
            test_artifact=args.test_artifact,
            output_dir=args.output_dir,
            mcp_config_paths=cfg_paths,
            batch_size=args.batch_size,
            dry_run=args.dry_run,
        )
        print(json.dumps(res, indent=2))
        return 0

    parser.print_help()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
