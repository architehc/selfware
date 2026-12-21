#!/usr/bin/env python3
"""BrowserStack Wave 18 Multi-Device Live Visual Verification Harness:
Hardened Pass A-C Control Plane, Real-iPad Visual Fixes (Findings A, B, C),
Transactional Hardware-Signed Diff Gate (P0 #3), Zero-Key Boot Recipes,
Resolved-IP Pinned LAN Rebinding Guard (P0 #4), Air-Gap Quiescence (P0 #2),
Honest OS Socket Telemetry (P1 #8), and MS8 Artifact-Bound SHA-256 Receipts (P1 #9).

Executes across 4 diverse physical BrowserStack phones & tablets (`MAX_CONCURRENT_SESSIONS = 2`,
pre-flight queue check confirming `0` running/queued builds, iPads isolated from iPhones):
  1. `android_pixel9_pro_flagship`: `Google Pixel 9 Pro-15.0` (Android 15 OLED flagship phone)
  2. `android_tab_a9_plus_tablet`: `Samsung Galaxy Tab A9 Plus-14.0` (Android 14 `>= 600dp` tablet)
  3. `ios_iphone16_pro_flagship`: `iPhone 16 Pro-18` (iOS 18 Dynamic Island flagship phone)
  4. `ipados_air13_2025_page_tablet`: `iPad Air 13 2025-18` (`13"` `1024x1366pt` iPadOS 18 tablet)

Captures and audits 6 canonical named real-device frames per device (`24` PNGs total) with
strict `0 B` cloud egress verification.

100% Python 3.9+ standard-library only (`--without-pip` bare-venv safe, zero f-string backslashes).
In-memory BrowserStack credentials only; zero secret persistence.
"""
from __future__ import annotations

import argparse
import contextlib
import datetime as dt
import hashlib
import json
import os
import pathlib
import re
import struct
import subprocess
import sys
import tempfile
import time
import zlib
from typing import Any, Dict, List, Mapping, Optional, Sequence, Set, Tuple

SCRIPT_DIR = pathlib.Path(__file__).resolve().parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

import run_browserstack_realworld_conditions as rw  # noqa: E402
import run_browserstack_substrate_deep_visual_tour as tour  # noqa: E402
import run_browserstack_wave9_visual_craft as wave9  # noqa: E402
import run_browserstack_wave12_frontier_shield_and_care as wave12  # noqa: E402
import verify_mobile_artifact_bound_evidence as ms8  # noqa: E402

SCHEMA_VERSION = "selfware-bs-wave18-hardened-control-plane/1.0"
RECEIPT_SCHEMA_VERSION = "selfware-device-tool-receipt/1.0"
SUITE_NAME = "browserstack_wave18_hardened_control_plane"
DEVICE_ACTIONS: Tuple[str, ...] = (
    "deploy",
    "capture",
    "dom_inspect",
    "visual_diff",
    "logs",
)
RECEIPT_MARKER = "SELFWARE_WAVE18_RECEIPT:"
RECEIPT_PART_MARKER = "SELFWARE_WAVE18_RECEIPT_PART:"
MASTER_BOARD_FILENAME = "wave18_hardened_control_plane_board.png"
FRAME_MANIFEST_FILENAME = "frame_by_frame_manifest.json"
MAX_CONCURRENT_SESSIONS = 2

MIN_STATUS_BAR_CONTRAST = 3.0
FROZEN_FRAME_DELTA_THRESHOLD = 0.001
VIDEO_CLIPPING_MIN_SESSION_SEC = 30.0
VIDEO_CLIPPING_MIN_DURATION_RATIO = 0.50

DEFAULT_PKG_DIR = pathlib.Path("/tmp/sw-wave18-pkg")
DEFAULT_ANDROID_APK = DEFAULT_PKG_DIR / "app-debug.apk"
DEFAULT_ANDROID_TEST_APK = DEFAULT_PKG_DIR / "app-debug-androidTest.apk"
DEFAULT_IOS_IPA = DEFAULT_PKG_DIR / "SelfwareSubstrate-ios-arm64.ipa"
DEFAULT_IOS_RUNNER_ZIP = DEFAULT_PKG_DIR / "SelfwareSubstrateRealDeviceUITests-Runner.zip"
DEFAULT_XCFRAMEWORK = DEFAULT_PKG_DIR / "SelfwareCore.xcframework"
DEFAULT_OUTPUT_DIR = pathlib.Path(
    "/Users/ivo/.gemini/antigravity-cli/brain/90e50ec0-cd2a-463e-95e5-3560cbc1c639/"
    "browserstack_wave18_hardened_control_plane"
)

ANDROID_TEST_CLASSES: Tuple[str, ...] = (
    "design.selfware.substrate.Wave18HardenedControlPlaneInstrumentedTest",
)
IOS_ONLY_TESTING: Tuple[str, ...] = (
    "SelfwareSubstrateRealDeviceUITests/Wave18HardenedControlPlaneRealDeviceUITests",
)

EXPECTED_WAVE18_MILESTONES: Tuple[str, ...] = (
    "01_hardened_hero_centered_shell",
    "02_control_plane_modes_pdvr_and_sandbox",
    "03_transactional_diff_sheet_fullpage_and_block",
    "04_models_zero_key_recipes_idiom_tier",
    "05_pinned_lan_pair_sheet_rebind_guard",
    "06_airgap_quiescence_and_honest_privacy_ledger",
)

REQUIRED_COMMON_ASSERTIONS: Tuple[str, ...] = (
    "control_plane_modes_and_pdvr_verified",
    "preview_sandbox_segregated_p0_3",
    "transactional_diff_fail_closed_p0_3",
    "zero_false_approved_once",
    "zero_key_four_boot_recipes_verified",
    "lan_rebinding_spoof_rejected_p0_4",
    "airgap_quiesced_active_transfers_zero_p0_2",
)

REQUIRED_IPAD_ASSERTIONS: Tuple[str, ...] = (
    "finding_a_hero_centered_verified",
    "finding_b_ipad_page_sheets_verified",
    "finding_c_idiom_tier_label_verified",
)

WAVE18_SLOTS: Tuple[tour.TourDeviceSlot, ...] = (
    tour.TourDeviceSlot(
        slot_id="android_pixel9_pro_flagship",
        platform="android",
        device_group="dg7_android_flagship_vulkan",
        role="Google Pixel 9 Pro Android 15 OLED Flagship — Hardened Control Plane & TrafficStats 0 B",
        form_factor="phone",
        preferred="Google Pixel 9 Pro-15.0",
        fallbacks=(
            "Google Pixel 9-15.0",
            "Google Pixel 8 Pro-14.0",
            "Google Pixel 8-14.0",
            "Samsung Galaxy S24 Ultra-14.0",
        ),
        min_os_major=13,
    ),
    tour.TourDeviceSlot(
        slot_id="android_tab_a9_plus_tablet",
        platform="android",
        device_group="dg5_android_floor_tablet",
        role="Samsung Galaxy Tab A9 Plus Android 14 (>=600dp) — Tablet Hardened Control Plane",
        form_factor="tablet",
        preferred="Samsung Galaxy Tab A9 Plus-14.0",
        fallbacks=("Samsung Galaxy Tab S9-13.0", "Samsung Galaxy Tab S8-12.0"),
        min_os_major=12,
    ),
    tour.TourDeviceSlot(
        slot_id="ios_iphone16_pro_flagship",
        platform="ios",
        device_group="dg3_ios_flagship_sme2",
        role="iPhone 16 Pro iOS 18 Dynamic Island Flagship — Hardened Control Plane & Honest Socket Ledger",
        form_factor="phone",
        preferred="iPhone 16 Pro-18",
        fallbacks=("iPhone 16-18", "iPhone 15 Pro-17"),
        min_os_major=17,
    ),
    tour.TourDeviceSlot(
        slot_id="ipados_air13_2025_page_tablet",
        platform="ios",
        device_group="dg4_ios_pro_tablet_m5",
        role="13in iPad Air 13 2025 iPadOS 18 (1024x1366pt) — Proving Real-iPad Fixes A, B, and C",
        form_factor="tablet",
        preferred="iPad Air 13 2025-18",
        fallbacks=(
            "iPad Pro 13 2024-18",
            "iPad Air 6-17",
            "iPad Air 13 2024-17",
        ),
        min_os_major=17,
    ),
)


_GENERIC_SECRET_PATTERNS: Tuple[Tuple[re.Pattern[str], str], ...] = (
    (
        re.compile(
            r"-----BEGIN(?:\s+[A-Z0-9]+)?\s+PRIVATE\s+KEY-----[\s\S]*?(?:-----END(?:\s+[A-Z0-9]+)?\s+PRIVATE\s+KEY-----|\Z)"
        ),
        "[REDACTED_PRIVATE_KEY]",
    ),
    (
        re.compile(r"(?<![A-Za-z0-9])(Bearer)\s+[A-Za-z0-9._+/=-]{8,}", re.IGNORECASE),
        r"\1 [REDACTED_AUTH]",
    ),
    (
        re.compile(r"(?<![A-Za-z0-9])AKIA[A-Z0-9]{16}(?![A-Za-z0-9])"),
        "[REDACTED_SECRET]",
    ),
    (
        re.compile(r"(?<![A-Za-z0-9])gh[pousr]_[A-Za-z0-9_]{8,}(?![A-Za-z0-9])"),
        "[REDACTED_SECRET]",
    ),
    (
        re.compile(r"(?<![A-Za-z0-9])github_pat_[A-Za-z0-9_]{12,}(?![A-Za-z0-9])"),
        "[REDACTED_SECRET]",
    ),
    (
        re.compile(r"(?<![A-Za-z])sk-[A-Za-z0-9_-]{8,}"),
        "[REDACTED_SECRET]",
    ),
    (
        re.compile(r"(?<![A-Za-z0-9])swpq1q[A-Za-z0-9]{6,}(?![A-Za-z0-9])", re.IGNORECASE),
        "[REDACTED_SECRET]",
    ),
)


def sanitize_wave18_text(
    text: str,
    user: str = "",
    key: str = "",
    extra_secrets: Sequence[str] = (),
) -> str:
    """Scrub BrowserStack credentials and generic secrets (`sk-*`, `ghp_*`, `AKIA*`, `swpq1q*`, `Bearer *`, PEM keys)."""
    if not text:
        return text
    env_secrets: List[str] = list(extra_secrets)
    bs_user = user or os.environ.get("BROWSERSTACK_USERNAME", "").strip()
    bs_key = key or os.environ.get("BROWSERSTACK_ACCESS_KEY", "").strip()
    for env_name in ("SELFWARE_API_KEY", "OPENAI_API_KEY", "ANTHROPIC_API_KEY"):
        val = os.environ.get(env_name, "").strip()
        if val:
            env_secrets.append(val)
    out = wave12.sanitize_text(text, user=bs_user, key=bs_key, extra_secrets=env_secrets)
    for pat, repl in _GENERIC_SECRET_PATTERNS:
        out = pat.sub(repl, out)
    return out


def sanitize_wave18_obj(
    obj: Any,
    user: str = "",
    key: str = "",
    extra_secrets: Sequence[str] = (),
) -> Any:
    """Recursively scrub every string inside a JSON-compatible Python structure."""
    if isinstance(obj, str):
        return sanitize_wave18_text(obj, user=user, key=key, extra_secrets=extra_secrets)
    if isinstance(obj, list):
        return [sanitize_wave18_obj(item, user=user, key=key, extra_secrets=extra_secrets) for item in obj]
    if isinstance(obj, tuple):
        return [sanitize_wave18_obj(item, user=user, key=key, extra_secrets=extra_secrets) for item in obj]
    if isinstance(obj, Mapping):
        return {
            sanitize_wave18_text(str(k), user=user, key=key, extra_secrets=extra_secrets): sanitize_wave18_obj(
                v, user=user, key=key, extra_secrets=extra_secrets
            )
            for k, v in obj.items()
        }
    return obj


def _emit_progress(msg: str, *, use_stderr: bool = False) -> None:
    stream = sys.stderr if use_stderr else sys.stdout
    print(msg, file=stream, flush=True)


def clamp_batch_size(batch_size: int) -> int:
    """Strictly enforce BrowserStack concurrency cap (`1 <= batch_size <= 2`)."""
    return max(1, min(MAX_CONCURRENT_SESSIONS, int(batch_size)))


def resolve_wave18_slots(
    slots: Sequence[tour.TourDeviceSlot],
    catalog: Optional[Sequence[wave9.CatalogDevice]],
    *,
    allow_unverified: bool = False,
) -> List[Dict[str, Any]]:
    """Resolve Wave 18 target device slots against BrowserStack's catalog."""
    return tour.resolve_device_slots(slots, catalog, allow_unverified=allow_unverified)


def plan_wave18_batches(
    resolved_slots: Sequence[Mapping[str, Any]],
    platform: str,
    batch_size: int = MAX_CONCURRENT_SESSIONS,
) -> List[List[Mapping[str, Any]]]:
    """Group resolved slots into `<= 2` device batches, isolating iPads from iPhones."""
    plat = platform.strip().lower()
    step = clamp_batch_size(batch_size)
    plat_slots = [
        s for s in resolved_slots if s.get("platform") == plat and s.get("resolved_device")
    ]
    batches: List[List[Mapping[str, Any]]] = []
    if plat == "ios":
        phones = [s for s in plat_slots if "ipad" not in str(s["resolved_device"]).lower()]
        tablets = [s for s in plat_slots if "ipad" in str(s["resolved_device"]).lower()]
        for grp in (phones, tablets):
            for idx in range(0, len(grp), step):
                batches.append(list(grp[idx : idx + step]))
    else:
        for idx in range(0, len(plat_slots), step):
            batches.append(list(plat_slots[idx : idx + step]))
    return batches


def _sha256_regular_file(path: pathlib.Path) -> Tuple[str, int]:
    if path.is_symlink():
        raise ValueError(f"symlink_artifact_rejected:{path}")
    if not path.is_file():
        raise ValueError(f"not_a_regular_file:{path}")
    h = hashlib.sha256()
    total = 0
    with path.open("rb") as fh:
        while True:
            chunk = fh.read(1024 * 1024)
            if not chunk:
                break
            total += len(chunk)
            h.update(chunk)
    if total <= 0:
        raise ValueError(f"empty_zero_byte_artifact:{path}")
    return h.hexdigest(), total


def compute_artifact_digest_entry(path: Optional[pathlib.Path]) -> Optional[Dict[str, Any]]:
    """Compute MS8 SHA-256 digest metadata for `.apk`, `.ipa`, `.zip`, or `.xcframework` dir."""
    if path is None or not path.exists() or path.is_symlink():
        return None
    if path.is_file():
        sha, size_bytes = _sha256_regular_file(path)
        return {
            "path": str(path),
            "kind": "file",
            "size_bytes": size_bytes,
            "sha256": sha,
        }
    if path.is_dir():
        entries: List[Tuple[str, str, int]] = []
        total_size = 0
        for root_str, dirnames, filenames in os.walk(path, followlinks=False):
            dirnames.sort()
            filenames.sort()
            cur_root = pathlib.Path(root_str)
            for dname in dirnames:
                if (cur_root / dname).is_symlink():
                    raise ValueError(f"symlink_dir_inside_bundle_rejected:{cur_root / dname}")
            for fname in filenames:
                fp = cur_root / fname
                if fp.is_symlink():
                    raise ValueError(f"symlink_file_inside_bundle_rejected:{fp}")
                rel_posix = fp.relative_to(path).as_posix()
                f_sha, f_len = _sha256_regular_file(fp)
                total_size += f_len
                entries.append((rel_posix, f_sha, f_len))
        if not entries:
            return None
        entries.sort(key=lambda item: item[0])
        bundle_hash = hashlib.sha256()
        bundle_hash.update(b"SELFWARE_DIR_BUNDLE_SHA256_V1\x00")
        newline = "\n"
        nul = "\x00"
        for rel_posix, f_sha, f_len in entries:
            rec = nul.join((rel_posix, str(f_len), f_sha)) + newline
            bundle_hash.update(rec.encode("utf-8"))
        return {
            "path": str(path),
            "kind": "directory_bundle",
            "files_count": len(entries),
            "size_bytes": total_size,
            "sha256": bundle_hash.hexdigest(),
        }
    return None


def collect_wave18_artifact_digests(
    *,
    android_apk: Optional[pathlib.Path],
    android_test_apk: Optional[pathlib.Path],
    ios_ipa: Optional[pathlib.Path],
    ios_runner_zip: Optional[pathlib.Path],
    xcframework: Optional[pathlib.Path] = None,
) -> Tuple[Dict[str, Dict[str, Any]], Dict[str, str]]:
    """Collect MS8 (`P1 #9` / Lean `#37`) SHA-256 digests for all staged mobile artifacts."""
    candidates: Tuple[Tuple[str, str, Optional[pathlib.Path]], ...] = (
        ("android_apk", "apk", android_apk),
        ("android_test_apk", "android_test_apk", android_test_apk),
        ("ios_ipa", "ipa", ios_ipa),
        ("ios_runner_zip", "ios_runner_zip", ios_runner_zip),
        ("ios_xcframework", "xcframework", xcframework),
    )
    detailed: Dict[str, Dict[str, Any]] = {}
    canonical_short: Dict[str, str] = {}
    for detail_key, canonical_key, candidate_path in candidates:
        entry = compute_artifact_digest_entry(candidate_path)
        if entry is not None:
            if canonical_key == "apk" and candidate_path is not None and candidate_path.is_file():
                apk_cert = ms8.extract_apk_signing_cert_sha256(candidate_path)
                if apk_cert is not None:
                    entry["signing_cert_sha256"] = apk_cert
            detailed[detail_key] = entry
            canonical_short[canonical_key] = str(entry["sha256"])
    return detailed, canonical_short


def check_browserstack_queue_quiescent(
    user: str,
    key: str,
    *,
    wait_timeout_sec: float = 180.0,
    poll_interval_sec: float = 8.0,
) -> Dict[str, Any]:
    """Verify BrowserStack App Automate has `0` running/queued builds before launching Wave 18."""
    deadline = time.time() + max(0.0, float(wait_timeout_sec))
    attempts = 0
    active_found: List[Dict[str, Any]] = []
    while True:
        attempts += 1
        active_found = []
        for plat_label, api_base in (("android", tour.ESPRESSO_API), ("ios", tour.XCUITEST_API)):
            for status_filter in ("running", "queued"):
                code, body = wave9._curl_call(
                    "GET",
                    f"{api_base}/builds?status={status_filter}&limit=10",
                    user,
                    key,
                    timeout=30,
                )
                if code == 200 and body.strip():
                    try:
                        parsed = json.loads(body)
                    except ValueError:
                        parsed = []
                    if isinstance(parsed, list):
                        for item in parsed:
                            b_obj = (
                                item.get("automation_build")
                                if isinstance(item, Mapping) and isinstance(item.get("automation_build"), Mapping)
                                else item
                            )
                            if isinstance(b_obj, Mapping):
                                st = str(b_obj.get("status") or "").lower()
                                if st in ("running", "queued"):
                                    active_found.append(
                                        {
                                            "platform": plat_label,
                                            "status": st,
                                            "hashed_id": str(b_obj.get("hashed_id") or b_obj.get("build_id") or ""),
                                        }
                                    )
        if not active_found or time.time() >= deadline:
            break
        time.sleep(max(1.0, float(poll_interval_sec)))

    return {
        "quiescent": len(active_found) == 0,
        "running_or_queued_count": len(active_found),
        "attempts": attempts,
        "active_builds": active_found,
        "checked_utc": dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
    }


def _ios_device_needs_runner_trust_unprofiled(device_name: str) -> bool:
    """iOS/iPadOS 18+ requires `ppq.apple.com` runner trust handshake before XCUITest starts."""
    low = device_name.strip().lower()
    if "ipad" in low:
        return True
    if "-" in low:
        os_part = low.rsplit("-", 1)[-1].split(".", 1)[0]
        if os_part.isdigit() and int(os_part) >= 18:
            return True
    return False


def build_wave18_payload(
    *,
    platform: str,
    devices: Sequence[str],
    app_url: str,
    test_suite_url: str,
    network_profile: Optional[str] = "airplane-mode",
    batch_index: int = 1,
) -> Dict[str, Any]:
    """Construct BrowserStack Espresso v2 or XCUITest v2 payload for Wave 18."""
    plat = platform.strip().lower()
    if plat not in ("android", "ios"):
        raise ValueError(f"Unsupported platform: {platform}")
    capped = list(devices)[:MAX_CONCURRENT_SESSIONS]
    if not capped:
        raise ValueError(f"At least one {plat} device is required.")

    needs_unprofiled_ios = plat == "ios" and any(
        _ios_device_needs_runner_trust_unprofiled(d) for d in capped
    )
    resolved_net = (
        None
        if (network_profile is None or needs_unprofiled_ios)
        else rw.normalize_network_profile_for_platform(network_profile, plat)
    )

    env_params: Dict[str, str] = {
        "SELFWARE_QA_PROFILE": "wave18_hardened_control_plane",
        "SELFWARE_REQUIRE_ZERO_EGRESS": "1",
    }
    if resolved_net:
        env_params["SELFWARE_NETWORK_PROFILE"] = resolved_net

    payload: Dict[str, Any] = {
        "app": app_url,
        "testSuite": test_suite_url,
        "devices": capped,
        "deviceLogs": True,
        "video": True,
        "networkLogs": False,
        "project": f"Selfware-v0.9.17-Wave18HardenedControlPlane-{plat.upper()}",
        "buildTag": f"wave18-hardened-control-plane-{plat}-b{batch_index}",
    }
    if resolved_net:
        payload["networkProfile"] = resolved_net
    if plat == "android":
        payload["class"] = list(ANDROID_TEST_CLASSES)
        payload["instrumentationParameters"] = env_params
    else:
        payload["only-testing"] = list(IOS_ONLY_TESTING)
        payload["environmentVariables"] = env_params
    return payload


def match_receipt_to_testcase(
    rec: Mapping[str, Any],
    idx: int,
    tcs: Sequence[Mapping[str, Any]],
) -> Optional[Mapping[str, Any]]:
    """Match a Wave 18 receipt strictly to its corresponding BrowserStack testcase."""
    if not tcs:
        return None
    tc_name_raw = str(rec.get("testcase_name") or "").strip().lower()
    if tc_name_raw:
        tc_short = tc_name_raw.rstrip("()")
        for tc in tcs:
            cand = str(tc.get("name") or tc.get("test") or "").strip().lower().rstrip("()")
            if cand and (cand == tc_short or tc_short in cand or cand in tc_short):
                return tc
    suite_raw = str(rec.get("suite") or "").strip().lower()
    if "controlplane" in suite_raw or "wave18" in suite_raw:
        for tc in tcs:
            cand = str(tc.get("name") or tc.get("test") or "").strip().lower()
            if "test01" in cand or "controlplane" in cand or "wave18" in cand:
                return tc
    return tcs[idx] if 0 <= idx < len(tcs) else tcs[-1]


def measure_status_bar_contrast(img: wave9.DecodedImage) -> float:
    """Measure top status-bar luminance contrast `(p999 + 0.05) / (p001 + 0.05)`."""
    w, h = img.width, img.height
    if w <= 0 or h <= 0:
        return 1.0
    band_h = max(4, min(h, int(round(h * 0.045))))
    step_x = max(1, w // 360)
    step_y = max(1, band_h // 48)
    buf = img.rgb
    lumas: List[float] = []
    for y in range(0, band_h, step_y):
        row_off = y * w * 3
        for x in range(0, w, step_x):
            o = row_off + x * 3
            lum = (0.2126 * buf[o] + 0.7152 * buf[o + 1] + 0.0722 * buf[o + 2]) / 255.0
            lumas.append(lum)
    if not lumas:
        return 1.0
    lumas.sort()
    n = len(lumas)
    p001 = lumas[min(n - 1, int(0.001 * n))]
    p999 = lumas[min(n - 1, int(0.999 * n))]
    return round((p999 + 0.05) / (p001 + 0.05), 2)


def compute_frame_pixel_delta(img_a: wave9.DecodedImage, img_b: wave9.DecodedImage) -> float:
    """Compute normalized mean RGB channel delta in `[0.0, 1.0]` across a `32x48` grid."""
    grid_w, grid_h = 32, 48
    wa, ha, ba = img_a.width, img_a.height, img_a.rgb
    wb, hb, bb = img_b.width, img_b.height, img_b.rgb
    if wa <= 0 or ha <= 0 or wb <= 0 or hb <= 0:
        return 0.0
    total_diff = 0.0
    samples = grid_w * grid_h
    for gy in range(grid_h):
        ya = (gy * ha) // grid_h
        yb = (gy * hb) // grid_h
        row_a = ya * wa * 3
        row_b = yb * wb * 3
        for gx in range(grid_w):
            xa = (gx * wa) // grid_w
            xb = (gx * wb) // grid_w
            oa = row_a + xa * 3
            ob = row_b + xb * 3
            total_diff += (
                abs(ba[oa] - bb[ob])
                + abs(ba[oa + 1] - bb[ob + 1])
                + abs(ba[oa + 2] - bb[ob + 2])
            )
    return round(total_diff / (samples * 3.0 * 255.0), 6)


def analyze_wave18_frame(
    png_path: pathlib.Path,
    *,
    crop_pillarbox: bool = True,
    min_status_bar_contrast: float = MIN_STATUS_BAR_CONTRAST,
) -> Dict[str, Any]:
    """Run pure-stdlib PNG decoding, pillarbox crop, luma, status-bar contrast & SHA-256."""
    raw = b""
    try:
        raw = png_path.read_bytes()
        sha256_hex = hashlib.sha256(raw).hexdigest()
        if not raw:
            raise ValueError("empty_zero_byte_png")
        decoded = wave9.decode_png_bytes(raw)
        if decoded.width <= 0 or decoded.height <= 0:
            raise ValueError(f"invalid_png_dimensions:{decoded.width}x{decoded.height}")
        cropped = wave9.crop_black_pillarbox(decoded) if crop_pillarbox else decoded
    except (ValueError, zlib.error, struct.error, OSError) as exc:
        sha256_hex = hashlib.sha256(raw).hexdigest() if raw else hashlib.sha256(b"").hexdigest()
        return {
            "name": png_path.stem,
            "path": str(png_path),
            "sha256": sha256_hex,
            "width_px": 0,
            "height_px": 0,
            "cropped_width_px": 0,
            "cropped_height_px": 0,
            "aspect_ratio": 0.0,
            "mean_luminance": 0.0,
            "std_luminance": 0.0,
            "top_zone_luminance": 0.0,
            "center_zone_luminance": 0.0,
            "bottom_zone_luminance": 0.0,
            "p95_p05_contrast_ratio": 1.0,
            "status_bar_contrast": 1.0,
            "status_bar_contrast_ok": False,
            "non_blank_healthy": False,
            "blank_frame_detected": True,
            "corrupt_png_frame": True,
            "decode_error": str(exc),
        }

    w, h = cropped.width, cropped.height
    step_x = max(1, w // 48)
    step_y = max(1, h // 72)
    top_y_cut = max(1, int(h * 0.12))
    bot_y_cut = min(h - 1, int(h * 0.88))

    all_luma: List[float] = []
    top_luma: List[float] = []
    mid_luma: List[float] = []
    bot_luma: List[float] = []
    data = cropped.rgb
    for y in range(0, h, step_y):
        row_off = y * w * 3
        for x in range(0, w, step_x):
            off = row_off + x * 3
            lum = (0.2126 * data[off] + 0.7152 * data[off + 1] + 0.0722 * data[off + 2]) / 255.0
            all_luma.append(lum)
            if y < top_y_cut:
                top_luma.append(lum)
            elif y >= bot_y_cut:
                bot_luma.append(lum)
            else:
                mid_luma.append(lum)

    n = max(1, len(all_luma))
    mean_y = sum(all_luma) / n
    var_y = max(0.0, sum((v - mean_y) ** 2 for v in all_luma) / n)
    std_y = var_y ** 0.5
    sorted_luma = sorted(all_luma)
    p01 = sorted_luma[min(len(sorted_luma) - 1, int(0.01 * len(sorted_luma)))]
    p05 = sorted_luma[min(len(sorted_luma) - 1, int(0.05 * len(sorted_luma)))]
    p95 = sorted_luma[min(len(sorted_luma) - 1, int(0.95 * len(sorted_luma)))]
    p99 = sorted_luma[min(len(sorted_luma) - 1, int(0.99 * len(sorted_luma)))]
    dyn_contrast = (p95 + 0.05) / (p05 + 0.05)
    dyn_contrast_wide = (p99 + 0.05) / (p01 + 0.05)

    sb_contrast = measure_status_bar_contrast(cropped)
    sb_ok = sb_contrast >= min_status_bar_contrast
    non_blank = std_y >= 0.015 and max(dyn_contrast, dyn_contrast_wide) >= 1.35

    return {
        "name": png_path.stem,
        "path": str(png_path),
        "sha256": sha256_hex,
        "width_px": decoded.width,
        "height_px": decoded.height,
        "cropped_width_px": w,
        "cropped_height_px": h,
        "aspect_ratio": round(h / max(1.0, float(w)), 3),
        "mean_luminance": round(mean_y, 4),
        "std_luminance": round(std_y, 4),
        "top_zone_luminance": round(sum(top_luma) / max(1, len(top_luma)), 4),
        "center_zone_luminance": round(sum(mid_luma) / max(1, len(mid_luma)), 4),
        "bottom_zone_luminance": round(sum(bot_luma) / max(1, len(bot_luma)), 4),
        "p95_p05_contrast_ratio": round(dyn_contrast, 2),
        "status_bar_contrast": sb_contrast,
        "status_bar_contrast_ok": sb_ok,
        "non_blank_healthy": non_blank,
        "blank_frame_detected": not non_blank,
    }


def evaluate_frame_transitions(
    frame_audits: Sequence[Mapping[str, Any]],
    *,
    crop_pillarbox: bool = True,
    is_named_sequence: bool = True,
) -> Dict[str, Any]:
    """Verify consecutive frames transition cleanly and are never frozen."""
    all_lumas = [float(fa.get("mean_luminance") or 0.0) for fa in frame_audits]
    luma_span = round((max(all_lumas) - min(all_lumas)) if len(all_lumas) >= 2 else 0.0, 4)

    decoded_list: List[Tuple[str, Optional[wave9.DecodedImage]]] = []
    for fa in frame_audits:
        p = pathlib.Path(str(fa.get("path") or ""))
        name = str(fa.get("name") or p.stem)
        if p.is_file():
            try:
                d = wave9.decode_png_bytes(p.read_bytes())
                if crop_pillarbox:
                    d = wave9.crop_black_pillarbox(d)
                decoded_list.append((name, d))
            except Exception:
                decoded_list.append((name, None))
        else:
            decoded_list.append((name, None))

    transitions: List[Dict[str, Any]] = []
    zero_change_pairs: List[str] = []
    deltas: List[float] = []
    for idx in range(1, len(decoded_list)):
        n_prev, img_prev = decoded_list[idx - 1]
        n_cur, img_cur = decoded_list[idx]
        px_delta = (
            compute_frame_pixel_delta(img_prev, img_cur)
            if (img_prev is not None and img_cur is not None)
            else 0.0
        )
        deltas.append(px_delta)
        is_frozen_pair = px_delta < FROZEN_FRAME_DELTA_THRESHOLD
        if is_frozen_pair:
            zero_change_pairs.append(f"{n_prev}->{n_cur}")
        transitions.append(
            {
                "from": n_prev,
                "to": n_cur,
                "pixel_delta": px_delta,
                "frozen": is_frozen_pair,
            }
        )

    if len(decoded_list) < 2:
        frozen_detected = False
    elif is_named_sequence:
        frozen_detected = bool(zero_change_pairs)
    else:
        frozen_detected = bool(deltas) and max(deltas) < FROZEN_FRAME_DELTA_THRESHOLD

    return {
        "luminance_span": luma_span,
        "max_adjacent_pixel_delta": max(deltas) if deltas else 0.0,
        "min_adjacent_pixel_delta": min(deltas) if deltas else 0.0,
        "frozen_ui_detected": frozen_detected,
        "zero_change_transitions": zero_change_pairs,
        "transitions": transitions,
    }


def extract_wave18_named_frames(
    mp4_path: pathlib.Path,
    tcs: Sequence[Mapping[str, Any]],
    receipts: Sequence[Mapping[str, Any]],
    shots_dir: pathlib.Path,
    dur: float,
    *,
    crop_pillarbox: bool = True,
) -> List[pathlib.Path]:
    """Extract and pillarbox-crop all 6 named Wave 18 PNGs aligned by testcase & luminance."""
    shots_dir.mkdir(parents=True, exist_ok=True)
    extracted: List[pathlib.Path] = []
    seen_names: Set[str] = set()

    for idx, rec in enumerate(receipts):
        milestones = [m for m in (rec.get("milestones") or []) if isinstance(m, dict)]
        if not milestones:
            continue
        tc = match_receipt_to_testcase(rec, idx, tcs)
        frag = wave9._parse_video_fragment(str(tc.get("video") or "")) if tc else None
        max_rel = max(float(m.get("elapsed_sec", 0.0)) for m in milestones)
        base_t = frag[0] if frag else 0.0

        if frag and dur > 1.0:
            t0_f, t1_f = frag
            seg_start = max(0.0, t0_f - 1.0)
            seg_end = min(dur, max(t1_f + 1.5, t0_f + max_rel + 2.0))
            seg_len = max(1.0, seg_end - seg_start)
            coarse = max(0.0, seg_start - 10.0)
            fine = seg_start - coarse
            with tempfile.TemporaryDirectory(prefix="sw_w18_align_") as td:
                td_p = pathlib.Path(td)
                cmd = ["ffmpeg", "-y", "-v", "error"]
                if coarse > 0.0:
                    cmd.extend(["-ss", f"{coarse:.2f}"])
                cmd.extend(["-i", str(mp4_path)])
                if fine > 0.0:
                    cmd.extend(["-ss", f"{fine:.2f}"])
                cmd.extend(
                    ["-t", f"{seg_len:.2f}", "-vf", "fps=2,scale=96:-1", str(td_p / "f_%04d.png")]
                )
                proc = subprocess.run(cmd, capture_output=True, text=True)
                grid: List[Tuple[float, float]] = []
                if proc.returncode == 0:
                    for fp in sorted(td_p.glob("f_*.png")):
                        try:
                            grid.append(
                                wave9.measure_active_screen_luma(
                                    wave9.decode_png_bytes(fp.read_bytes())
                                )
                            )
                        except Exception:
                            grid.append((0.5, 0.0))
                if grid:
                    lo = max(0.2, t0_f - 0.5)
                    hi = max(lo, min(seg_end - max_rel, t1_f - max_rel + 1.25))
                    best_score = 1e9
                    best_base = t0_f
                    cand = lo
                    while cand <= hi + 0.01:
                        score = 0.0
                        for ms in milestones:
                            m_rel = float(ms.get("elapsed_sec", 0.0))
                            gi = max(
                                0,
                                min(
                                    len(grid) - 1,
                                    int(round(((cand + m_rel) - seg_start) * 2.0)),
                                ),
                            )
                            my, sy = grid[gi]
                            ty = float(ms.get("mean_luminance", 0.5))
                            ts_std = float(ms.get("std_luminance", 0.15))
                            score += abs(my - ty) + 0.85 * abs(sy - ts_std)
                            if sy < 0.035:
                                score += 1.25
                        if score < best_score:
                            best_score = score
                            best_base = cand
                        cand += 0.25
                    base_t = best_base

        for ms in milestones:
            ms_name = wave9.slugify(str(ms.get("name") or "milestone"))
            if ms_name in seen_names:
                continue
            out_png = shots_dir / f"{ms_name}.png"
            if out_png.is_file() and out_png.stat().st_size >= 1024:
                extracted.append(out_png)
                seen_names.add(ms_name)
                continue
            raw_ts = base_t + float(ms.get("elapsed_sec", 0.0))
            min_ts = max(0.45, (frag[0] + 0.35) if frag else 0.45)
            max_ts = (
                min(max(min_ts, dur - 0.25), frag[1] + 0.85)
                if (frag and dur > 0.5)
                else (max(min_ts, dur - 0.25) if dur > 0.5 else raw_ts)
            )
            center_ts = min(max(min_ts, raw_ts), max_ts)
            target_mean = float(ms.get("mean_luminance", 0.5))
            target_std = float(ms.get("std_luminance", 0.15))

            best_img: Optional[wave9.DecodedImage] = None
            best_raw_bytes: Optional[bytes] = None
            best_cand_score = 1e9

            with tempfile.TemporaryDirectory(prefix="sw_w18_pick_") as pick_td:
                pick_dir = pathlib.Path(pick_td)
                offsets = (0.0, -0.35, 0.35, -0.70, 0.70)
                for off_idx, off in enumerate(offsets):
                    cand_ts = min(max(min_ts, center_ts + off), max_ts)
                    cand_png = pick_dir / f"cand_{off_idx}.png"
                    if not wave9._extract_video_frame(mp4_path, cand_ts, cand_png):
                        continue
                    raw_bytes = cand_png.read_bytes()
                    try:
                        decoded = wave9.decode_png_bytes(raw_bytes)
                        processed = (
                            wave9.crop_black_pillarbox(decoded) if crop_pillarbox else decoded
                        )
                        my, sy = wave9.measure_image_luma(processed)
                        cand_score = (
                            abs(my - target_mean) + 0.85 * abs(sy - target_std) + 0.04 * abs(off)
                        )
                        if sy < 0.030:
                            cand_score += 2.0
                        if cand_score < best_cand_score:
                            best_cand_score = cand_score
                            best_img = processed
                            best_raw_bytes = raw_bytes
                    except Exception:
                        if best_raw_bytes is None:
                            best_raw_bytes = raw_bytes

            if best_img is not None:
                out_png.write_bytes(
                    wave9.encode_png_rgb(best_img.width, best_img.height, best_img.rgb)
                )
                extracted.append(out_png)
                seen_names.add(ms_name)
            elif best_raw_bytes is not None:
                out_png.write_bytes(best_raw_bytes)
                extracted.append(out_png)
                seen_names.add(ms_name)

    return extracted


def _parse_optional_duration_sec(raw: Any) -> Optional[float]:
    """Parse a positive BrowserStack session duration in seconds, returning None if absent/invalid."""
    if isinstance(raw, bool) or raw is None:
        return None
    if isinstance(raw, (int, float)):
        val = float(raw)
        return val if val > 0.0 else None
    text = str(raw).strip().rstrip("sS").replace(",", "")
    if not text:
        return None
    try:
        val = float(text)
    except ValueError:
        return None
    return val if val > 0.0 else None


def evaluate_video_clipping(
    duration_sec: float,
    session_duration_sec: Optional[float] = None,
    *,
    min_session_sec: float = VIDEO_CLIPPING_MIN_SESSION_SEC,
    min_duration_ratio: float = VIDEO_CLIPPING_MIN_DURATION_RATIO,
) -> Tuple[bool, Optional[float]]:
    """Detect silent BrowserStack MP4 video clipping (e.g. `6.17s / 509s`).

    When `session_duration_sec` is supplied and `>= min_session_sec` (default `30s`),
    any recording with `duration_sec / session_duration_sec < min_duration_ratio`
    (default `0.50`) fails closed with `video_clipped = True`.
    """
    sess_dur = _parse_optional_duration_sec(session_duration_sec)
    if sess_dur is None:
        return False, None
    vid_dur = max(0.0, float(duration_sec))
    ratio = round(vid_dur / sess_dur, 4)
    clipped = bool(sess_dur >= float(min_session_sec) and (vid_dur / sess_dur) < float(min_duration_ratio))
    return clipped, ratio


def inspect_video_frame_by_frame(
    mp4_path: pathlib.Path,
    *,
    sample_fps: float = 1.0,
    max_frames: int = 60,
    frames_dir: Optional[pathlib.Path] = None,
    crop_pillarbox: bool = True,
    min_status_bar_contrast: float = MIN_STATUS_BAR_CONTRAST,
    start_sec: float = 0.0,
    end_sec: Optional[float] = None,
    session_duration_sec: Optional[float] = None,
) -> Dict[str, Any]:
    """Extract dense `frame_NNNN.png` video frames via `ffprobe`+`ffmpeg` and run pure-stdlib checks."""
    ts = dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    parsed_session_dur = _parse_optional_duration_sec(session_duration_sec)
    if not mp4_path.is_file():
        missing_clipped, missing_ratio = evaluate_video_clipping(0.0, parsed_session_dur)
        missing_viols = [f"video_file_missing:{mp4_path}"]
        if missing_clipped and parsed_session_dur is not None:
            missing_viols.append(
                f"video_clipped:duration=0.00s/session={parsed_session_dur:.2f}s"
                f"_ratio={missing_ratio:.4f}<{VIDEO_CLIPPING_MIN_DURATION_RATIO:.2f}"
            )
        return {
            "schema_version": SCHEMA_VERSION,
            "timestamp_utc": ts,
            "video_path": str(mp4_path),
            "duration_sec": 0.0,
            "session_duration_sec": round(parsed_session_dur, 3) if parsed_session_dur is not None else None,
            "video_clipped": missing_clipped,
            "video_duration_ratio": missing_ratio,
            "start_sec": round(max(0.0, float(start_sec)), 3),
            "sample_fps": sample_fps,
            "max_frames": max_frames,
            "frames_extracted_count": 0,
            "blank_frames_count": 0,
            "cold_start_splash_frames_count": 0,
            "low_status_bar_contrast_count": 0,
            "max_adjacent_pixel_delta": 0.0,
            "min_adjacent_pixel_delta": 0.0,
            "frozen_ui_detected": False,
            "all_frames_healthy": False,
            "violations": missing_viols,
            "frames": [],
        }

    dur = wave9._probe_video_duration(mp4_path)
    video_clipped, video_duration_ratio = evaluate_video_clipping(dur, parsed_session_dur)
    seek_start = max(0.0, float(start_sec))
    if dur > 0.0 and seek_start >= dur - 1.0:
        seek_start = 0.0
    seek_end = min(dur, float(end_sec)) if (end_sec is not None and dur > 0.0) else dur
    if end_sec is not None and dur <= 0.0:
        seek_end = float(end_sec)
    if seek_end <= seek_start + 1.0:
        seek_end = dur
    eff_dur = max(0.0, seek_end - seek_start) if seek_end > 0.0 else 0.0
    capped_frames = max(1, int(max_frames))
    req_fps = max(0.1, float(sample_fps))
    eff_fps = req_fps
    if eff_dur > 0.0 and eff_dur * req_fps > capped_frames:
        eff_fps = max(0.1, capped_frames / eff_dur)

    temp_ctx: Optional[tempfile.TemporaryDirectory[str]] = None
    if frames_dir is None:
        temp_ctx = tempfile.TemporaryDirectory(prefix="sw_w18_frames_")
        work_dir = pathlib.Path(temp_ctx.name)
    else:
        work_dir = frames_dir
        work_dir.mkdir(parents=True, exist_ok=True)
        for old_f in work_dir.glob("frame_*.png"):
            old_f.unlink()

    try:
        vf_expr = f"fps={eff_fps:.4f},scale='min(720,iw)':-2"
        cmd = ["ffmpeg", "-y", "-v", "error"]
        if seek_start > 0.0:
            cmd.extend(["-ss", f"{seek_start:.2f}"])
        cmd.extend(["-i", str(mp4_path)])
        if end_sec is not None and eff_dur > 0.0:
            cmd.extend(["-t", f"{eff_dur:.2f}"])
        cmd.extend(
            [
                "-vf",
                vf_expr,
                "-frames:v",
                str(capped_frames),
                str(work_dir / "frame_%04d.png"),
            ]
        )
        proc = subprocess.run(cmd, capture_output=True, text=True)
        frame_files = sorted(work_dir.glob("frame_*.png"))
        violations: List[str] = []
        if proc.returncode != 0:
            violations.append(f"ffmpeg_extract_failed:rc={proc.returncode}")
        if not frame_files:
            violations.append("no_video_frames_extracted")

        frame_entries: List[Dict[str, Any]] = []
        prev_img: Optional[wave9.DecodedImage] = None
        deltas: List[float] = []
        low_sb_cnt = 0

        for idx, fp in enumerate(frame_files, 1):
            audit = analyze_wave18_frame(
                fp,
                crop_pillarbox=crop_pillarbox,
                min_status_bar_contrast=min_status_bar_contrast,
            )
            cur_img: Optional[wave9.DecodedImage] = None
            if not audit.get("corrupt_png_frame"):
                try:
                    cur_img = wave9.decode_png_bytes(fp.read_bytes())
                    if crop_pillarbox:
                        cur_img = wave9.crop_black_pillarbox(cur_img)
                except (ValueError, zlib.error, struct.error, OSError):
                    cur_img = None
            adj_delta: Optional[float] = None
            if prev_img is not None and cur_img is not None:
                adj_delta = compute_frame_pixel_delta(prev_img, cur_img)
                deltas.append(adj_delta)
            prev_img = cur_img

            if not audit["status_bar_contrast_ok"]:
                low_sb_cnt += 1

            entry = dict(audit)
            entry["frame_index"] = idx
            entry["timestamp_sec"] = round(seek_start + (idx - 1) / eff_fps, 2)
            entry["adjacent_pixel_delta"] = adj_delta
            frame_entries.append(entry)

        frozen_ui = bool(len(frame_entries) >= 2 and deltas and max(deltas) < FROZEN_FRAME_DELTA_THRESHOLD)

        blank_indices = [
            int(f["frame_index"]) for f in frame_entries if f.get("blank_frame_detected")
        ]
        consecutive_blank = 0
        max_consecutive_blank = 0
        for f in frame_entries:
            if f.get("blank_frame_detected"):
                consecutive_blank += 1
                max_consecutive_blank = max(max_consecutive_blank, consecutive_blank)
            else:
                consecutive_blank = 0

        by_idx = {int(f["frame_index"]): f for f in frame_entries}
        cold_start_splash_indices: List[int] = []
        active_blank_indices: List[int] = []
        min_blank_idx = min(blank_indices) if blank_indices else 0
        max_blank_idx = max(blank_indices) if blank_indices else 0
        no_preceding_active = bool(blank_indices) and all(
            bool(f.get("blank_frame_detected"))
            for f in frame_entries
            if int(f["frame_index"]) < min_blank_idx
        )
        is_leading_cold_start_cluster = (
            bool(blank_indices)
            and no_preceding_active
            and min_blank_idx == 1
            and len(frame_entries) >= 6
            and max_consecutive_blank <= 3
            and len(blank_indices) <= 3
            and max_blank_idx == len(blank_indices)
            and all(
                float(by_idx[bi].get("timestamp_sec") or 0.0) <= 10.5
                for bi in blank_indices
            )
            and sum(
                1
                for f in frame_entries
                if int(f["frame_index"]) > max_blank_idx and not f.get("blank_frame_detected")
            )
            >= 5
        )
        for b_idx in blank_indices:
            if is_leading_cold_start_cluster:
                cold_start_splash_indices.append(b_idx)
            else:
                active_blank_indices.append(b_idx)

        effective_blank_cnt = len(active_blank_indices)
        if effective_blank_cnt > 0:
            violations.append(f"blank_video_frames={effective_blank_cnt}")
        if low_sb_cnt > 0:
            violations.append(f"low_status_bar_contrast_frames={low_sb_cnt}")
        if frozen_ui:
            violations.append("frozen_ui_all_video_frames_identical")
        if video_clipped and parsed_session_dur is not None:
            violations.append(
                f"video_clipped:duration={dur:.2f}s/session={parsed_session_dur:.2f}s"
                f"_ratio={video_duration_ratio:.4f}<{VIDEO_CLIPPING_MIN_DURATION_RATIO:.2f}"
            )

        all_healthy = bool(frame_entries) and not violations and not video_clipped
        return {
            "schema_version": SCHEMA_VERSION,
            "timestamp_utc": ts,
            "video_path": str(mp4_path),
            "duration_sec": round(dur, 3),
            "session_duration_sec": round(parsed_session_dur, 3) if parsed_session_dur is not None else None,
            "video_clipped": video_clipped,
            "video_duration_ratio": video_duration_ratio,
            "start_sec": round(seek_start, 3),
            "sample_fps": round(eff_fps, 4),
            "max_frames": capped_frames,
            "frames_extracted_count": len(frame_entries),
            "blank_frames_count": effective_blank_cnt,
            "cold_start_splash_frames_count": len(cold_start_splash_indices),
            "low_status_bar_contrast_count": low_sb_cnt,
            "max_adjacent_pixel_delta": max(deltas) if deltas else 0.0,
            "min_adjacent_pixel_delta": min(deltas) if deltas else 0.0,
            "frozen_ui_detected": frozen_ui,
            "all_frames_healthy": all_healthy,
            "violations": violations,
            "frames": frame_entries,
        }
    finally:
        if temp_ctx is not None:
            temp_ctx.cleanup()


def _reassemble_chunked_receipts(combined: str) -> List[Dict[str, Any]]:
    """Reassemble `SELFWARE_WAVE18_RECEIPT_PART:<idx>/<total>:<chunk>` lines if logcat split a large JSON."""
    parts: Dict[int, Tuple[int, str]] = {}
    for line in combined.splitlines():
        pos = line.find(RECEIPT_PART_MARKER)
        if pos < 0:
            continue
        rest = line[pos + len(RECEIPT_PART_MARKER) :]
        colon1 = rest.find(":")
        if colon1 <= 0 or "/" not in rest[:colon1]:
            continue
        hdr = rest[:colon1].strip()
        chunk = rest[colon1 + 1 :]
        idx_s, tot_s = hdr.split("/", 1)
        if idx_s.isdigit() and tot_s.isdigit():
            parts[int(idx_s)] = (int(tot_s), chunk)
    if not parts:
        return []
    totals = {v[0] for v in parts.values()}
    if len(totals) != 1:
        return []
    total = next(iter(totals))
    if total <= 0 or not all(i in parts for i in range(1, total + 1)):
        return []
    joined = "".join(parts[i][1] for i in range(1, total + 1))
    try:
        obj = json.loads(joined)
        return [obj] if isinstance(obj, dict) else []
    except ValueError:
        return []


def parse_wave18_logs(
    log_texts: Sequence[str],
    *,
    is_ipad_slot: bool = False,
) -> Dict[str, Any]:
    """Parse `SELFWARE_WAVE18_RECEIPT:` JSON lines, P0/P1 assertions, iPad Findings A-C, and TrafficStats."""
    newline = "\n"
    combined = newline.join(t for t in log_texts if t)
    raw_receipts = wave9.extract_balanced_json_after(combined, RECEIPT_MARKER)
    if not raw_receipts:
        raw_receipts = _reassemble_chunked_receipts(combined)
    traffic_deltas = [int(m.group(1)) for m in wave9.TRAFFICSTATS_RE.finditer(combined)]

    dedup_receipts: List[Dict[str, Any]] = []
    seen_sigs: Set[str] = set()
    for r in raw_receipts:
        if not isinstance(r, dict):
            continue
        sig = f"{r.get('suite')}:{r.get('testcase_name')}:{len(r.get('milestones') or [])}"
        if sig not in seen_sigs:
            seen_sigs.add(sig)
            dedup_receipts.append(r)

    violations: List[str] = []
    egress_vals: List[int] = list(traffic_deltas)
    for td in traffic_deltas:
        if td > 0:
            violations.append(f"Non-zero TrafficStats UID TX delta={td} B")

    logged_milestones: List[str] = []
    logged_set: Set[str] = set()
    merged_assertions: Dict[str, Any] = {}

    if not dedup_receipts:
        violations.append("missing_wave18_receipt")

    for r in dedup_receipts:
        for key_name in ("ambient_egress_bytes", "cloud_egress_bytes"):
            val = r.get(key_name)
            if isinstance(val, (int, float)) and not isinstance(val, bool):
                ival = int(val)
                egress_vals.append(ival)
                if ival > 0:
                    violations.append(f"Receipt {key_name}={ival} B > 0")
        if r.get("zero_egress_verified") is False:
            violations.append("Receipt reported zero_egress_verified=false")

        r_viols = r.get("violations")
        if isinstance(r_viols, list):
            for rv in r_viols:
                if rv:
                    violations.append(f"receipt_violation:{rv}")

        if int(r.get("touch_target_violations_count") or 0) > 0:
            violations.append(
                f"touch_target_violations_count={r.get('touch_target_violations_count')}"
            )
        if int(r.get("clipped_elements_count") or 0) > 0:
            violations.append(f"clipped_elements_count={r.get('clipped_elements_count')}")

        assertions_map = r.get("assertions")
        if isinstance(assertions_map, Mapping):
            for a_key, a_val in assertions_map.items():
                key_str = str(a_key)
                if key_str in merged_assertions and merged_assertions[key_str] is not True:
                    pass
                else:
                    merged_assertions[key_str] = a_val
                if a_val is False:
                    violations.append(f"assertion_failed:{key_str}=false")
                elif a_val is not True:
                    violations.append(
                        f"assertion_failed:{key_str}=non_true_{type(a_val).__name__}"
                    )
        elif assertions_map is not None:
            violations.append(
                f"invalid_assertions_map:{type(assertions_map).__name__}"
            )

        for ms in r.get("milestones") or []:
            if isinstance(ms, dict) and ms.get("name"):
                nm = wave9.slugify(str(ms["name"]))
                if nm not in logged_set:
                    logged_set.add(nm)
                    logged_milestones.append(nm)

    if dedup_receipts:
        for expected_ms in EXPECTED_WAVE18_MILESTONES:
            if expected_ms not in logged_set:
                violations.append(f"missing_milestone:{expected_ms}")
        for req_key in REQUIRED_COMMON_ASSERTIONS:
            if merged_assertions.get(req_key) is not True:
                violations.append(f"missing_or_false_assertion:{req_key}")
        if is_ipad_slot:
            for ipad_key in REQUIRED_IPAD_ASSERTIONS:
                if merged_assertions.get(ipad_key) is not True:
                    violations.append(f"ipad_finding_unverified:{ipad_key}")

    has_proof = bool(dedup_receipts) and (
        bool(egress_vals)
        or all(r.get("zero_egress_verified") is True for r in dedup_receipts)
    )
    ambient_egress = max(egress_vals) if egress_vals else (0 if has_proof else None)
    zero_ok = bool(has_proof and ambient_egress == 0 and not violations)
    all_6_logged = all(m in logged_set for m in EXPECTED_WAVE18_MILESTONES)
    all_assertions_ok = (
        bool(dedup_receipts)
        and all_6_logged
        and bool(merged_assertions)
        and all(v is True for v in merged_assertions.values())
        and not violations
    )

    return {
        "receipts": dedup_receipts,
        "receipts_count": len(dedup_receipts),
        "traffic_stats_deltas": traffic_deltas,
        "ambient_egress_bytes": ambient_egress,
        "zero_egress_verified": zero_ok,
        "all_wave18_assertions_verified": all_assertions_ok,
        "assertions": merged_assertions,
        "milestone_names": logged_milestones,
        "all_6_milestones_logged": all_6_logged,
        "ipad_findings_abc_verified": (
            all(merged_assertions.get(k) is True for k in REQUIRED_IPAD_ASSERTIONS)
            if is_ipad_slot
            else None
        ),
        "violations": violations,
    }


def render_wave18_master_board(
    device_records: Sequence[Mapping[str, Any]],
    output_path: pathlib.Path,
    *,
    mode: str = "live",
    timestamp_utc: Optional[str] = None,
) -> Dict[str, Any]:
    """Compose pure-Python stdlib PNG contact sheet (`wave18_hardened_control_plane_board.png`)."""
    ts = timestamp_utc or dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%d %H:%M UTC")
    cols_per_device = len(EXPECTED_WAVE18_MILESTONES)
    tile_w, tile_h = 264, 420
    pad_x, pad_y = 16, 18
    row_header_h = 46
    row_h = row_header_h + tile_h + 40
    margin_x = 24
    header_h = 114
    width = margin_x * 2 + cols_per_device * tile_w + (cols_per_device - 1) * pad_x
    rows = max(1, len(device_records))
    height = header_h + rows * (row_h + pad_y) + 48

    bg = (11, 15, 22)
    panel = (20, 26, 36)
    tile_bg = (28, 36, 48)
    border = (78, 104, 142)
    fg = (241, 245, 249)
    muted = (160, 174, 192)
    green = (45, 200, 148)
    amber = (232, 182, 78)
    rose = (232, 102, 98)

    c = wave9._Canvas(width, height, bg)
    c.fill_rect(margin_x, 18, width - margin_x, 98, panel)
    c.stroke_rect(margin_x, 18, width - margin_x, 98, border, t=1)
    c.draw_text(
        margin_x + 18,
        30,
        "SELFWARE WAVE 18 HARDENED CONTROL PLANE: 4-DEVICE VISUAL BOARD (24 FRAMES)",
        fg,
        scale=2,
        max_px=width - 80,
    )
    pass_cnt = sum(
        1 for r in device_records if str(r.get("session_status", "")).lower() == "passed"
    )
    zero_cnt = sum(1 for r in device_records if r.get("zero_egress_verified"))
    total_shots = sum(len(r.get("screenshot_paths") or []) for r in device_records)
    sub = (
        f"MODE: {mode.upper()} | {pass_cnt}/{len(device_records)} PASS | "
        f"FRAMES: {total_shots}/24 | 0 B EGRESS: {zero_cnt}/{len(device_records)} | {ts}"
    )
    all_green = bool(
        device_records and pass_cnt == len(device_records) and zero_cnt == len(device_records)
    )
    c.draw_text(
        margin_x + 18,
        64,
        sub,
        green if all_green else amber,
        scale=2,
        max_px=width - 80,
    )

    for r_idx, rec in enumerate(device_records):
        ry = header_h + r_idx * (row_h + pad_y)
        c.fill_rect(margin_x, ry, width - margin_x, ry + row_h, panel)
        c.stroke_rect(margin_x, ry, width - margin_x, ry + row_h, border, t=1)

        dev_label = str(rec.get("device_key") or rec.get("resolved_device") or "UNKNOWN")
        plat = str(rec.get("platform") or "").upper()
        ff = str(rec.get("form_factor") or "phone").upper()
        st = str(rec.get("session_status") or "planned").upper()
        st_col = green if st == "PASSED" else (rose if st == "FAILED" else amber)
        ipad_tag = " | IPAD FIXES A/B/C" if rec.get("ipad_findings_abc_verified") else ""
        c.draw_text(
            margin_x + 16,
            ry + 14,
            f"{plat} ({ff}) | {dev_label}{ipad_tag}",
            fg,
            scale=2,
            max_px=width - 520,
        )
        shots = [
            pathlib.Path(p)
            for p in (rec.get("screenshot_paths") or [])
            if pathlib.Path(p).is_file()
        ]
        eg_txt = "0 B EGRESS" if rec.get("zero_egress_verified") else "EGRESS PENDING"
        c.draw_text(
            width - margin_x - 420,
            ry + 14,
            f"{st} | {len(shots)}/6 PNGS | {eg_txt}",
            st_col,
            scale=2,
            max_px=404,
        )

        by_stem = {sp.stem.lower(): sp for sp in shots}
        for col_idx, expected_name in enumerate(EXPECTED_WAVE18_MILESTONES):
            tx = margin_x + col_idx * (tile_w + pad_x)
            ty = ry + row_header_h
            c.fill_rect(tx, ty, tx + tile_w, ty + tile_h, tile_bg)
            c.stroke_rect(tx, ty, tx + tile_w, ty + tile_h, border, t=1)

            sp = by_stem.get(expected_name.lower())
            if sp is not None:
                try:
                    decoded = wave9.crop_black_pillarbox(
                        wave9.decode_png_bytes(sp.read_bytes())
                    )
                    scale_fit = min((tile_w - 8) / decoded.width, (tile_h - 8) / decoded.height)
                    nw = max(1, int(round(decoded.width * scale_fit)))
                    nh = max(1, int(round(decoded.height * scale_fit)))
                    thumb = wave9.resize_rgb_image(decoded, nw, nh)
                    ox = tx + (tile_w - nw) // 2
                    oy = ty + (tile_h - nh) // 2
                    c.blit(ox, oy, thumb)
                except Exception:
                    c.draw_text(
                        tx + 12,
                        ty + tile_h // 2,
                        "DECODE ERR",
                        rose,
                        scale=1,
                        max_px=tile_w - 24,
                    )
            else:
                placeholder = "PLANNED" if mode == "dry_run" else "MISSING"
                c.draw_text(
                    tx + 28,
                    ty + tile_h // 2,
                    placeholder,
                    muted if mode == "dry_run" else rose,
                    scale=2,
                    max_px=tile_w - 40,
                )
            c.draw_text(
                tx + 6,
                ty + tile_h + 12,
                expected_name,
                muted,
                scale=1,
                max_px=tile_w - 12,
            )

    c.draw_text(
        margin_x,
        height - 30,
        f"SCHEMA {SCHEMA_VERSION} | BATCH_SIZE <= {MAX_CONCURRENT_SESSIONS} | P0 #2/#3/#4 + IPAD A/B/C | 0 B EGRESS",
        muted,
        scale=2,
        max_px=width - 2 * margin_x,
    )
    output_path.parent.mkdir(parents=True, exist_ok=True)
    png_bytes = c.to_png_bytes()
    output_path.write_bytes(png_bytes)
    w_chk, h_chk = wave9.inspect_png_header(png_bytes)
    return {
        "path": str(output_path),
        "width": w_chk,
        "height": h_chk,
        "size_bytes": len(png_bytes),
        "sha256": hashlib.sha256(png_bytes).hexdigest(),
    }


def _resolve_wave18_git_sha(explicit_git_sha: Optional[str] = None) -> Optional[str]:
    if explicit_git_sha is not None and str(explicit_git_sha).strip():
        cand = str(explicit_git_sha).strip().lower()
        if not ms8.is_valid_git_sha40(cand):
            raise ValueError(f"invalid_or_placeholder_git_sha:{explicit_git_sha!r}")
        return cand
    try:
        return ms8._resolve_repo_git_sha40(SCRIPT_DIR.parent)
    except ValueError:
        return None


def _hash_nonempty_logs(log_chunks: Sequence[str]) -> Optional[str]:
    joined = "\n".join(chunk for chunk in log_chunks if chunk)
    if not joined.strip():
        return None
    return hashlib.sha256(joined.encode("utf-8")).hexdigest()


def build_wave18_summary(
    *,
    mode: str,
    batch_size: int,
    resolved_slots: Sequence[Mapping[str, Any]],
    builds: Sequence[Mapping[str, Any]],
    records: Sequence[Mapping[str, Any]],
    artifact_sha256_digests: Mapping[str, Mapping[str, Any]],
    canonical_artifacts: Mapping[str, str],
    catalog_source: Optional[str] = None,
    master_board_meta: Optional[Mapping[str, Any]] = None,
    batch_plan: Optional[Mapping[str, Any]] = None,
    preflight_queue_check: Optional[Mapping[str, Any]] = None,
    git_sha: Optional[str] = None,
    android_log_sha256: Optional[str] = None,
    ios_log_sha256: Optional[str] = None,
    upstream_receipt: Optional[Mapping[str, Any]] = None,
) -> Dict[str, Any]:
    """Assemble `summary.json` with MS8 artifact SHA-256 bindings, P0/P1 gates, and iPad A-C checks."""
    ts = dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    total = len(records)
    passing = sum(
        1 for r in records if str(r.get("session_status", "")).lower() == "passed"
    )
    zero_eg = sum(1 for r in records if r.get("zero_egress_verified") is True)
    full_6_frames = sum(
        1
        for r in records
        if int(r.get("named_wave18_frames_count") or 0) == len(EXPECTED_WAVE18_MILESTONES)
    )
    assertions_ok_cnt = sum(
        1 for r in records if r.get("all_wave18_assertions_verified") is True
    )
    ipad_recs = [
        r
        for r in records
        if str(r.get("platform") or "").lower() == "ios"
        and str(r.get("form_factor") or "").lower() == "tablet"
    ]
    ipad_abc_ok = all(r.get("ipad_findings_abc_verified") is True for r in ipad_recs)

    android_recs = [r for r in records if str(r.get("platform") or "").lower() == "android"]
    ios_recs = [r for r in records if str(r.get("platform") or "").lower() == "ios"]
    android_passed = bool(android_recs) and all(
        str(r.get("session_status") or "").lower() == "passed" for r in android_recs
    )
    ios_passed = bool(ios_recs) and all(
        str(r.get("session_status") or "").lower() == "passed" for r in ios_recs
    )

    total_frames = sum(len(r.get("screenshot_paths") or []) for r in records)
    healthy_frames = sum(int(r.get("healthy_frames_count") or 0) for r in records)

    all_ok = (
        total > 0
        and passing == total
        and zero_eg == total
        and full_6_frames == total
        and assertions_ok_cnt == total
        and ipad_abc_ok
    )
    if mode == "dry_run":
        trust = "dry_run_plan_only"
        bs_outcome = "planned"
    elif mode == "audit":
        trust = "local_audit_verified" if all_ok else "fail_closed"
        bs_outcome = "passed" if all_ok else "failed"
    else:
        trust = "live_real_device_verified" if all_ok else "live_partial_or_failed"
        bs_outcome = "passed" if all_ok else "failed"

    sessions_summary = [
        {
            "slot_id": r.get("slot_id"),
            "platform": r.get("platform"),
            "device_key": r.get("device_key"),
            "session_id": r.get("session_id"),
            "status": r.get("session_status"),
        }
        for r in records
    ]

    resolved_git_sha = _resolve_wave18_git_sha(git_sha)
    apk_cert_sha: Optional[str] = None
    apk_meta = artifact_sha256_digests.get("android_apk")
    if isinstance(apk_meta, Mapping) and isinstance(apk_meta.get("signing_cert_sha256"), str):
        apk_cert_sha = str(apk_meta["signing_cert_sha256"]).strip().lower()

    suites_payload: Dict[str, Dict[str, Any]] = {}
    if upstream_receipt is not None:
        if not isinstance(upstream_receipt, Mapping):
            raise ValueError("upstream_receipt_must_be_mapping")
        up_sha = upstream_receipt.get("git_sha", upstream_receipt.get("git_commit"))
        if not ms8.is_valid_git_sha40(up_sha):
            raise ValueError(f"upstream_receipt_invalid_git_sha:{up_sha!r}")
        if resolved_git_sha is not None and str(up_sha).strip().lower() != resolved_git_sha:
            raise ValueError(
                f"upstream_receipt_git_sha_mismatch:upstream={up_sha},wave18={resolved_git_sha}"
            )
        if resolved_git_sha is None:
            resolved_git_sha = str(up_sha).strip().lower()
        up_suites = upstream_receipt.get("suites")
        if not isinstance(up_suites, Mapping):
            raise ValueError("upstream_receipt_missing_suites_mapping")
        for host_suite in ("rust_mobile_core", "android_unit_tests", "ios_unit_tests"):
            if host_suite not in up_suites:
                continue
            raw_entry = up_suites[host_suite]
            if not isinstance(raw_entry, Mapping):
                raise ValueError(f"upstream_suite_not_mapping:{host_suite}")
            expected_keys = ms8._expected_artifact_keys_for_suite(host_suite, canonical_artifacts)
            allowed_shas = {canonical_artifacts[k] for k in expected_keys if k in canonical_artifacts}
            up_art_sha = str(raw_entry.get("artifact_sha256") or "").strip().lower()
            if allowed_shas and up_art_sha not in allowed_shas:
                raise ValueError(
                    f"upstream_suite_artifact_sha256_mismatch:{host_suite}:got={up_art_sha},expected={sorted(allowed_shas)}"
                )
            suites_payload[host_suite] = dict(raw_entry)

    if android_recs and "apk" in canonical_artifacts and android_log_sha256:
        and_exec = sum(
            max(1, int(r.get("testcases_passed") or 0))
            for r in android_recs
            if str(r.get("session_status") or "").lower() == "passed"
        )
        and_failed = sum(
            1 for r in android_recs if str(r.get("session_status") or "").lower() != "passed"
        )
        and_suite: Dict[str, Any] = {
            "status": "passed" if (android_passed and and_exec > 0) else "failed",
            "executed_tests": and_exec,
            "failed_tests": and_failed,
            "ignored_tests": 0,
            "explicit_ignored_benchmarks": [],
            "artifact_sha256": canonical_artifacts["apk"],
            "tested_apk_sha256": canonical_artifacts["apk"],
            "executed_log_sha256": android_log_sha256,
        }
        if apk_cert_sha:
            and_suite["tested_signing_cert_sha256"] = apk_cert_sha
        if "android_test_apk" in canonical_artifacts:
            and_suite["test_artifact_sha256"] = canonical_artifacts["android_test_apk"]
        suites_payload["android_instrumentation"] = and_suite

    ios_art_sha = canonical_artifacts.get("ipa") or canonical_artifacts.get("xcframework")
    if ios_recs and ios_art_sha and ios_log_sha256:
        ios_exec = sum(
            max(1, int(r.get("testcases_passed") or 0))
            for r in ios_recs
            if str(r.get("session_status") or "").lower() == "passed"
        )
        ios_failed = sum(
            1 for r in ios_recs if str(r.get("session_status") or "").lower() != "passed"
        )
        suites_payload["ios_ui_tests"] = {
            "status": "passed" if (ios_passed and ios_exec > 0) else "failed",
            "executed_tests": ios_exec,
            "failed_tests": ios_failed,
            "ignored_tests": 0,
            "explicit_ignored_benchmarks": [],
            "artifact_sha256": ios_art_sha,
            "executed_log_sha256": ios_log_sha256,
        }

    total_cloud_egress = 0
    for r in records:
        eg_val = r.get("ambient_egress_bytes")
        if isinstance(eg_val, (int, float)) and not isinstance(eg_val, bool) and eg_val > 0:
            total_cloud_egress += int(eg_val)

    verification_plane = "browserstack_cloud" if mode == "live" else "local_fixture_dry_run"

    summary_out: Dict[str, Any] = {
        "schema_version": SCHEMA_VERSION,
        "suite": SUITE_NAME,
        "timestamp_utc": ts,
        "git_sha": resolved_git_sha,
        "mode": mode,
        "verification_plane": verification_plane,
        "cloud_egress_bytes": total_cloud_egress,
        "trust_state": trust,
        "browserstack_outcome": bs_outcome,
        "android_tests_passed": android_passed if android_recs else (mode == "audit" and all_ok),
        "ios_tests_passed": ios_passed if ios_recs else (mode == "audit" and all_ok),
        "catalog_source": catalog_source,
        "concurrency_limit": batch_size,
        "preflight_queue_check": dict(preflight_queue_check) if preflight_queue_check else None,
        "artifact_sha256_digests": {k: dict(v) for k, v in artifact_sha256_digests.items()},
        "artifacts": dict(canonical_artifacts),
        "suites": suites_payload,
        "expected_milestones_per_device": list(EXPECTED_WAVE18_MILESTONES),
        "devices_total": total,
        "devices_passing": passing,
        "devices_zero_egress_verified": zero_eg,
        "all_devices_zero_egress_verified": bool(total > 0 and zero_eg == total),
        "devices_all_assertions_verified": assertions_ok_cnt,
        "ipad_findings_abc_verified": bool(ipad_abc_ok and (ipad_recs or not ios_recs)),
        "devices_all_6_frames_captured": full_6_frames,
        "total_screenshots_pulled": total_frames,
        "total_healthy_frames": healthy_frames,
        "batch_plan": dict(batch_plan) if batch_plan else None,
        "master_contact_sheet": dict(master_board_meta) if master_board_meta else None,
        "device_resolution": list(resolved_slots),
        "builds": list(builds),
        "sessions": sessions_summary,
        "devices": list(records),
    }
    if apk_cert_sha:
        summary_out["apk_signing_cert_sha256"] = apk_cert_sha
    return sanitize_wave18_obj(summary_out)


def render_wave18_report_markdown(summary: Mapping[str, Any]) -> str:
    """Render structured `report.md` summarizing 4 devices, 24 frames, MS8 digests, and iPad fixes."""
    tot = summary.get("devices_total", 0)
    lines: List[str] = [
        "# Wave 18 Multi-Device BrowserStack Visual Verification Report",
        "",
        "## Hardened Control Plane, Real-iPad Fixes (`A, B, C`), P0 `#2/#3/#4` & MS8 Artifact Binding",
        "",
        f"- **Schema Version:** `{summary.get('schema_version')}`",
        f"- **Mode / Trust State:** `{summary.get('mode')}` / `{summary.get('trust_state')}`",
        f"- **Timestamp (UTC):** `{summary.get('timestamp_utc')}`",
        f"- **Concurrency Cap:** `batch_size <= {summary.get('concurrency_limit')}` (`MAX_CONCURRENT_SESSIONS = 2`, iPads isolated from iPhones)",
        f"- **Physical Devices Passing:** `{summary.get('devices_passing')}/{tot}`",
        f"- **Devices Zero Egress Verified (`0 B` Cloud/WAN TX):** `{summary.get('devices_zero_egress_verified')}/{tot}` (`all_devices_zero_egress_verified = {summary.get('all_devices_zero_egress_verified')}`)",
        f"- **13\" iPad Air Real-Device Fixes (`Findings A, B, C`) Verified:** `{summary.get('ipad_findings_abc_verified')}`",
        f"- **Devices With All 6 Canonical Named Frames:** `{summary.get('devices_all_6_frames_captured')}/{tot}`",
        f"- **Total Canonical Screenshots Audited / Healthy:** `{summary.get('total_screenshots_pulled')}` / `{summary.get('total_healthy_frames')}`",
        "",
        "## MS8 Artifact-Bound SHA-256 Digests (`P1 #9` / Lean `#37`)",
        "",
        "| Artifact | Kind | Size (Bytes) | SHA-256 |",
        "|---|---|---|---|",
    ]
    digests = summary.get("artifact_sha256_digests") or {}
    if isinstance(digests, Mapping) and digests:
        for a_name, a_meta in digests.items():
            if isinstance(a_meta, Mapping):
                lines.append(
                    f"| `{a_name}` | `{a_meta.get('kind')}` | `{a_meta.get('size_bytes')}` | `{a_meta.get('sha256')}` |"
                )
    else:
        lines.append("| `(none staged in dry-run)` | `-` | `-` | `-` |")

    lines.extend(
        [
            "",
            "## Device Verification Matrix (`4` Physical Devices x `6` Canonical Frames = `24` PNGs)",
            "",
            "| Slot | Platform | Form Factor | Device | Status | Named PNGs | Healthy | iPad A/B/C | Cloud Egress |",
            "|---|---|---|---|---|---|---|---|---|",
        ]
    )
    for rec in summary.get("devices") or []:
        slot_id = str(rec.get("slot_id") or "-")
        plat = str(rec.get("platform") or "").upper()
        ff = str(rec.get("form_factor") or "phone")
        dev = str(rec.get("device_key") or rec.get("resolved_device") or "unknown")
        st = str(rec.get("session_status") or "planned").upper()
        n_named = int(rec.get("named_wave18_frames_count") or 0)
        n_healthy = int(rec.get("healthy_frames_count") or 0)
        ipad_col = (
            "VERIFIED"
            if rec.get("ipad_findings_abc_verified") is True
            else ("N/A" if rec.get("ipad_findings_abc_verified") is None else "FAILED")
        )
        eg = "0 B VERIFIED" if rec.get("zero_egress_verified") else "UNVERIFIED"
        lines.append(
            f"| `{slot_id}` | {plat} | {ff} | `{dev}` | **{st}** | `{n_named}/6` | `{n_healthy}/6` | {ipad_col} | `{eg}` |"
        )

    board_meta = summary.get("master_contact_sheet")
    if isinstance(board_meta, Mapping) and board_meta.get("path"):
        lines.extend(
            [
                "",
                "## Master Visual Contact Sheet",
                "",
                f"- **File:** `{board_meta.get('path')}`",
                f"- **Dimensions:** `{board_meta.get('width')}x{board_meta.get('height')}` px (`{board_meta.get('size_bytes')}` bytes)",
                f"- **SHA-256:** `{board_meta.get('sha256')}`",
                "",
            ]
        )
    newline = "\n"
    return newline.join(lines)


def _evaluate_device_artifacts(
    *,
    slot: Mapping[str, Any],
    device_key: str,
    build_id: Optional[str],
    session_id: Optional[str],
    dashboard_url: Optional[str],
    initial_status: str,
    tcs: Sequence[Mapping[str, Any]],
    log_texts: Sequence[str],
    pulled_shots: Sequence[pathlib.Path],
    mp4_path: Optional[pathlib.Path],
    frames_dir: Optional[pathlib.Path],
    sample_fps: float = 1.0,
    max_frames: int = 60,
    min_status_bar_contrast: float = MIN_STATUS_BAR_CONTRAST,
    session_duration_sec: Optional[float] = None,
) -> Tuple[Dict[str, Any], Optional[Dict[str, Any]]]:
    plat = str(slot.get("platform") or "android").lower()
    is_ipad_slot = plat == "ios" and (
        str(slot.get("form_factor") or "").lower() == "tablet" or "ipad" in device_key.lower()
    )
    parsed = parse_wave18_logs(log_texts, is_ipad_slot=is_ipad_slot)

    shot_by_stem = {p.stem.lower(): p for p in pulled_shots if p.is_file()}
    ordered_shots: List[pathlib.Path] = []
    seen_paths: Set[pathlib.Path] = set()
    for ms_name in EXPECTED_WAVE18_MILESTONES:
        p = shot_by_stem.get(ms_name.lower())
        if p is not None and p not in seen_paths:
            ordered_shots.append(p)
            seen_paths.add(p)

    crop_pb = plat == "android"
    audits = [
        analyze_wave18_frame(
            p,
            crop_pillarbox=crop_pb,
            min_status_bar_contrast=min_status_bar_contrast,
        )
        for p in ordered_shots
    ]
    healthy_count = sum(
        1
        for a in audits
        if a.get("non_blank_healthy") and a.get("status_bar_contrast_ok")
    )

    trans_eval = evaluate_frame_transitions(
        audits,
        crop_pillarbox=crop_pb,
        is_named_sequence=True,
    )

    video_manifest: Optional[Dict[str, Any]] = None
    if mp4_path is not None and mp4_path.is_file():
        tc_start_sec = 0.0
        tc_end_sec: Optional[float] = None
        max_ms_elapsed = 0.0
        for rec in parsed.get("receipts") or []:
            ms_list = [m for m in (rec.get("milestones") or []) if isinstance(m, Mapping)]
            if ms_list:
                max_ms_elapsed = max(
                    max_ms_elapsed,
                    max(float(m.get("elapsed_sec") or 0.0) for m in ms_list),
                )
        for tc in tcs:
            frag = wave9._parse_video_fragment(str(tc.get("video") or ""))
            if frag is not None:
                t0_f, t1_f = frag
                tc_start_sec = (t0_f + 3.5) if (t1_f - t0_f >= 8.0) else t0_f
                tc_end_sec = (
                    min(t1_f, t0_f + max_ms_elapsed + 1.5) if max_ms_elapsed > 0.0 else t1_f
                )
                break
        video_manifest = inspect_video_frame_by_frame(
            mp4_path,
            sample_fps=sample_fps,
            max_frames=max_frames,
            frames_dir=frames_dir,
            crop_pillarbox=crop_pb,
            min_status_bar_contrast=min_status_bar_contrast,
            start_sec=tc_start_sec,
            end_sec=tc_end_sec,
            session_duration_sec=session_duration_sec,
        )

    expected_set = {m.lower() for m in EXPECTED_WAVE18_MILESTONES}
    named_count = sum(1 for p in ordered_shots if p.stem.lower() in expected_set)

    violations = list(parsed["violations"])
    if named_count < len(EXPECTED_WAVE18_MILESTONES):
        violations.append(
            f"captured_named_frames={named_count}_expected_{len(EXPECTED_WAVE18_MILESTONES)}"
        )
    for a in audits:
        if a.get("corrupt_png_frame"):
            violations.append(
                f"corrupt_png_frame:{a.get('name')}:{a.get('decode_error') or 'decode_failed'}"
            )
        elif a.get("blank_frame_detected"):
            violations.append(f"blank_milestone_frame:{a.get('name')}")
        if not a.get("corrupt_png_frame") and not a.get("status_bar_contrast_ok"):
            violations.append(
                f"low_status_bar_contrast:{a.get('name')}={a.get('status_bar_contrast')}"
            )
    if trans_eval["frozen_ui_detected"]:
        joined_z = ",".join(trans_eval["zero_change_transitions"]) or "identical"
        violations.append(f"frozen_ui_milestone_transitions:{joined_z}")
    if video_manifest is not None:
        for vv in video_manifest.get("violations") or []:
            violations.append(f"video:{vv}")

    sess_status = initial_status
    if (
        not parsed["zero_egress_verified"]
        or not parsed["all_wave18_assertions_verified"]
        or violations
    ):
        sess_status = "failed"

    frozen_any = bool(
        trans_eval["frozen_ui_detected"]
        or (video_manifest and video_manifest.get("frozen_ui_detected"))
    )
    video_clipped = bool(video_manifest and video_manifest.get("video_clipped"))
    video_duration_ratio = (
        video_manifest.get("video_duration_ratio")
        if video_manifest is not None
        else None
    )

    rec_entry: Dict[str, Any] = {
        "slot_id": slot.get("slot_id"),
        "platform": plat,
        "role": slot.get("role", ""),
        "form_factor": slot.get("form_factor", "phone"),
        "device_group": slot.get("device_group", "unknown"),
        "device_key": device_key,
        "build_id": build_id,
        "session_id": session_id,
        "dashboard_url": dashboard_url,
        "session_status": sess_status,
        "testcases_passed": sum(
            1 for tc in tcs if str(tc.get("status", "")).lower() == "passed"
        ),
        "testcases_total": len(tcs),
        "zero_egress_verified": parsed["zero_egress_verified"],
        "all_wave18_assertions_verified": parsed["all_wave18_assertions_verified"],
        "ipad_findings_abc_verified": parsed["ipad_findings_abc_verified"],
        "ambient_egress_bytes": parsed["ambient_egress_bytes"],
        "named_wave18_frames_count": named_count,
        "healthy_frames_count": healthy_count,
        "luminance_span": trans_eval["luminance_span"],
        "frozen_ui_detected": frozen_any,
        "video_clipped": video_clipped,
        "video_duration_ratio": video_duration_ratio,
        "zero_change_transitions": trans_eval["zero_change_transitions"],
        "assertions": parsed["assertions"],
        "receipts": parsed["receipts"],
        "violations": violations,
        "screenshot_paths": [str(p) for p in ordered_shots],
        "screenshot_audits": audits,
        "video_inspection": (
            {k: v for k, v in video_manifest.items() if k != "frames"}
            if video_manifest is not None
            else None
        ),
    }
    return rec_entry, video_manifest


def _infer_slot_for_audit_dir(dpath: pathlib.Path) -> Dict[str, Any]:
    meta_path = dpath / "device_meta.json"
    if meta_path.is_file():
        try:
            meta = json.loads(meta_path.read_text(encoding="utf-8"))
            if isinstance(meta, dict):
                return {
                    "slot_id": str(meta.get("slot_id") or dpath.name),
                    "platform": str(meta.get("platform") or "android").lower(),
                    "form_factor": str(meta.get("form_factor") or "phone").lower(),
                    "device_group": str(meta.get("device_group") or "audit_local"),
                    "device_key": str(meta.get("device_key") or dpath.name),
                    "role": str(meta.get("role") or "Offline audit device"),
                }
        except ValueError:
            pass

    low = dpath.name.lower()
    for s in WAVE18_SLOTS:
        if s.slot_id.lower() == low or wave9.slugify(s.preferred) in low:
            return {
                "slot_id": s.slot_id,
                "platform": s.platform,
                "form_factor": s.form_factor,
                "device_group": s.device_group,
                "device_key": s.preferred,
                "role": s.role,
            }
    plat = "ios" if ("ios" in low or "iphone" in low or "ipad" in low) else "android"
    ff = "tablet" if ("tab" in low or "ipad" in low) else "phone"
    return {
        "slot_id": dpath.name,
        "platform": plat,
        "form_factor": ff,
        "device_group": "audit_local",
        "device_key": dpath.name,
        "role": "Offline audit device",
    }


def _collect_audit_dir_logs(dpath: pathlib.Path) -> List[str]:
    logs: List[str] = []
    for pat in ("*.log", "*.txt"):
        for fp in sorted(dpath.glob(pat)):
            if fp.is_file():
                try:
                    logs.append(fp.read_text(encoding="utf-8", errors="replace"))
                except OSError:
                    pass
    return logs


def run_audit_dir_mode(
    audit_dir: pathlib.Path,
    output_dir: pathlib.Path,
    *,
    inspect_video: Optional[pathlib.Path] = None,
    sample_fps: float = 1.0,
    max_frames: int = 60,
    min_status_bar_contrast: float = MIN_STATUS_BAR_CONTRAST,
    session_duration_sec: Optional[float] = None,
    android_apk: Optional[pathlib.Path] = None,
    android_test_apk: Optional[pathlib.Path] = None,
    ios_ipa: Optional[pathlib.Path] = None,
    ios_runner_zip: Optional[pathlib.Path] = None,
    xcframework: Optional[pathlib.Path] = None,
    git_sha: Optional[str] = None,
    upstream_receipt: Optional[Mapping[str, Any]] = None,
) -> Tuple[Dict[str, Any], Optional[Dict[str, Any]]]:
    """Offline hermetic `--audit-dir` evaluation without BrowserStack credentials."""
    if not audit_dir.exists():
        raise FileNotFoundError(f"Audit directory does not exist: {audit_dir}")
    output_dir.mkdir(parents=True, exist_ok=True)

    excluded_dir_names = {"video_frames", "frames", "screenshots"}
    subdirs = [
        p
        for p in sorted(audit_dir.iterdir())
        if p.is_dir() and not p.name.startswith(".") and p.name not in excluded_dir_names
    ]
    direct_pngs = [
        p
        for p in sorted(audit_dir.glob("*.png"))
        if p.is_file() and p.name != MASTER_BOARD_FILENAME
    ]
    direct_shots_dir = audit_dir / "screenshots"
    has_direct_shots = bool(direct_pngs) or (
        direct_shots_dir.is_dir() and any(direct_shots_dir.glob("*.png"))
    )

    device_dirs = subdirs if (subdirs and not has_direct_shots) else [audit_dir]
    records: List[Dict[str, Any]] = []
    video_manifests: List[Dict[str, Any]] = []
    android_audit_logs: List[str] = []
    ios_audit_logs: List[str] = []

    for dpath in device_dirs:
        slot = _infer_slot_for_audit_dir(dpath)
        shots_sub = dpath / "screenshots"
        source_dir = shots_sub if shots_sub.is_dir() else dpath
        pngs = [
            p
            for p in sorted(source_dir.glob("*.png"))
            if p.is_file() and p.name != MASTER_BOARD_FILENAME
        ]
        logs = _collect_audit_dir_logs(dpath)
        if str(slot.get("platform") or "android").lower() == "ios":
            ios_audit_logs.extend(logs)
        else:
            android_audit_logs.extend(logs)
        mp4_candidates = sorted(p for p in dpath.glob("*.mp4") if p.is_file())
        dev_mp4: Optional[pathlib.Path] = mp4_candidates[0] if mp4_candidates else None
        if dev_mp4 is None and len(device_dirs) == 1 and inspect_video is not None:
            dev_mp4 = inspect_video

        dev_frames_dir = output_dir / wave9.slugify(str(slot["slot_id"])) / "video_frames"
        dev_tcs: List[Dict[str, Any]] = []
        dev_session_dur = _parse_optional_duration_sec(session_duration_sec)
        sess_detail_fp = dpath / "session_detail.json"
        if sess_detail_fp.is_file():
            try:
                sess_detail_obj = json.loads(sess_detail_fp.read_text(encoding="utf-8"))
                dev_tcs = wave9._iter_session_testcases(sess_detail_obj)
                if dev_session_dur is None and isinstance(sess_detail_obj, Mapping):
                    dev_session_dur = _parse_optional_duration_sec(
                        sess_detail_obj.get("duration")
                        if sess_detail_obj.get("duration") is not None
                        else sess_detail_obj.get("session_duration_sec")
                    )
            except (OSError, ValueError):
                dev_tcs = []

        rec, v_man = _evaluate_device_artifacts(
            slot=slot,
            device_key=str(slot["device_key"]),
            build_id=None,
            session_id=None,
            dashboard_url=None,
            initial_status="passed",
            tcs=dev_tcs,
            log_texts=logs,
            pulled_shots=pngs,
            mp4_path=dev_mp4,
            frames_dir=dev_frames_dir,
            sample_fps=sample_fps,
            max_frames=max_frames,
            min_status_bar_contrast=min_status_bar_contrast,
            session_duration_sec=dev_session_dur,
        )
        records.append(rec)
        if v_man is not None:
            v_man_copy = dict(v_man)
            v_man_copy["slot_id"] = slot["slot_id"]
            v_man_copy["device_key"] = slot["device_key"]
            video_manifests.append(v_man_copy)

    newline = "\n"
    combined_manifest: Optional[Dict[str, Any]] = None
    if video_manifests:
        combined_manifest = (
            video_manifests[0]
            if len(video_manifests) == 1
            else {
                "schema_version": SCHEMA_VERSION,
                "timestamp_utc": dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
                "videos_count": len(video_manifests),
                "all_frames_healthy": all(vm.get("all_frames_healthy") for vm in video_manifests),
                "frozen_ui_detected": any(vm.get("frozen_ui_detected") for vm in video_manifests),
                "video_clipped": any(vm.get("video_clipped") for vm in video_manifests),
                "videos": video_manifests,
            }
        )
        (output_dir / FRAME_MANIFEST_FILENAME).write_text(
            json.dumps(combined_manifest, indent=2) + newline,
            encoding="utf-8",
        )

    detailed_digests, canonical_artifacts = collect_wave18_artifact_digests(
        android_apk=android_apk,
        android_test_apk=android_test_apk,
        ios_ipa=ios_ipa,
        ios_runner_zip=ios_runner_zip,
        xcframework=xcframework,
    )
    board_meta = render_wave18_master_board(
        records,
        output_dir / MASTER_BOARD_FILENAME,
        mode="audit",
    )
    summary = sanitize_wave18_obj(
        build_wave18_summary(
            mode="audit",
            batch_size=MAX_CONCURRENT_SESSIONS,
            resolved_slots=[],
            builds=[],
            records=records,
            artifact_sha256_digests=detailed_digests,
            canonical_artifacts=canonical_artifacts,
            catalog_source=f"offline_audit_dir:{audit_dir}",
            master_board_meta=board_meta,
            git_sha=git_sha,
            android_log_sha256=_hash_nonempty_logs(android_audit_logs),
            ios_log_sha256=_hash_nonempty_logs(ios_audit_logs),
            upstream_receipt=upstream_receipt,
        )
    )
    if combined_manifest is not None:
        combined_manifest = sanitize_wave18_obj(combined_manifest)
        (output_dir / FRAME_MANIFEST_FILENAME).write_text(
            json.dumps(combined_manifest, indent=2) + newline,
            encoding="utf-8",
        )
    (output_dir / "summary.json").write_text(
        sanitize_wave18_text(json.dumps(summary, indent=2)) + newline,
        encoding="utf-8",
    )
    (output_dir / "report.md").write_text(
        sanitize_wave18_text(render_wave18_report_markdown(summary)) + newline,
        encoding="utf-8",
    )
    return summary, combined_manifest


def _try_promote_ios_direct_attachments(
    direct_urls: Sequence[str],
    milestones: Sequence[Mapping[str, Any]],
    shots_dir: pathlib.Path,
    user: str,
    key: str,
) -> List[pathlib.Path]:
    """Download native Retina XCTAttachment PNGs directly to canonical milestone filenames when 1:1."""
    if len(direct_urls) != len(EXPECTED_WAVE18_MILESTONES) or len(milestones) != len(
        EXPECTED_WAVE18_MILESTONES
    ):
        return []
    promoted: List[pathlib.Path] = []
    with tempfile.TemporaryDirectory(prefix="sw_w18_direct_") as td:
        td_p = pathlib.Path(td)
        cand_files: List[Tuple[pathlib.Path, pathlib.Path]] = []
        for idx, (su, ms) in enumerate(zip(direct_urls, milestones)):
            tmp_png = td_p / f"raw_{idx:02d}.png"
            if not wave9._download_asset(su, tmp_png, user, key) or tmp_png.stat().st_size < 1024:
                return []
            try:
                decoded = wave9.decode_png_bytes(tmp_png.read_bytes())
                _, sy = wave9.measure_image_luma(decoded)
                if sy < 0.020:
                    return []
            except Exception:
                return []
            ms_name = wave9.slugify(str(ms.get("name") or EXPECTED_WAVE18_MILESTONES[idx]))
            cand_files.append((tmp_png, shots_dir / f"{ms_name}.png"))
        for src, dst in cand_files:
            dst.write_bytes(src.read_bytes())
            promoted.append(dst)
    return promoted


def _execute_platform(
    *,
    platform: str,
    app_artifact: pathlib.Path,
    test_artifact: pathlib.Path,
    resolved_slots: Sequence[Mapping[str, Any]],
    output_dir: pathlib.Path,
    user: str,
    key: str,
    batch_size: int,
    omit_network_profile: bool = False,
    sample_fps: float = 1.0,
    max_frames: int = 60,
) -> Tuple[List[Dict[str, Any]], List[Dict[str, Any]], List[Dict[str, Any]]]:
    plat = platform.strip().lower()
    api_base = tour.ESPRESSO_API if plat == "android" else tour.XCUITEST_API
    batches = plan_wave18_batches(resolved_slots, plat, batch_size=batch_size)
    if not batches:
        return [], [], []

    if not app_artifact.is_file():
        raise FileNotFoundError(f"Required {plat} app artifact not found: {app_artifact}")
    if not test_artifact.is_file():
        raise FileNotFoundError(f"Required {plat} test-suite artifact not found: {test_artifact}")

    app_mib = app_artifact.stat().st_size / 1048576.0
    suite_mib = test_artifact.stat().st_size / 1048576.0
    print(f"[upload] {app_artifact.name} ({app_mib:.1f} MiB) -> {plat} app", flush=True)
    app_url = wave9._upload_bs_file(api_base, "app", app_artifact, "app_url", user, key)
    print(f"[upload] {test_artifact.name} ({suite_mib:.1f} MiB) -> {plat} test-suite", flush=True)
    suite_url = wave9._upload_bs_file(
        api_base, "test-suite", test_artifact, "test_suite_url", user, key
    )

    builds: List[Dict[str, Any]] = []
    records: List[Dict[str, Any]] = []
    video_manifests: List[Dict[str, Any]] = []
    newline = "\n"

    for b_idx, batch_slots in enumerate(batches, 1):
        devs = [str(s["resolved_device"]) for s in batch_slots]
        queue_snap = check_browserstack_queue_quiescent(user, key, wait_timeout_sec=120.0)
        print(
            f"[queue]  pre-batch {plat} {b_idx}/{len(batches)} active={queue_snap['running_or_queued_count']}",
            flush=True,
        )
        print(f"[launch] {plat} batch {b_idx}/{len(batches)}: {devs}", flush=True)
        cur_net: Optional[str] = (
            None
            if (
                omit_network_profile
                or (plat == "ios" and any(_ios_device_needs_runner_trust_unprofiled(d) for d in devs))
            )
            else "airplane-mode"
        )
        fallbacks: List[str] = []
        build_id: Optional[str] = None
        used_payload: Dict[str, Any] = {}

        for _ in range(4):
            payload = build_wave18_payload(
                platform=plat,
                devices=devs,
                app_url=app_url,
                test_suite_url=suite_url,
                network_profile=cur_net,
                batch_index=b_idx,
            )
            code, body = wave9._curl_call(
                "POST", f"{api_base}/build", user, key, json_body=payload, timeout=120
            )
            resp = json.loads(body) if body.strip() else {}
            if code in (200, 201) and resp.get("build_id"):
                build_id = str(resp["build_id"])
                used_payload = payload
                break
            sanitized_body = wave12.sanitize_text(body, user, key)
            clean_err = sanitized_body.replace(newline, " ")[:180]
            if cur_net == "airplane-mode":
                fallbacks.append(f"airplane-mode->no-network ({clean_err})")
                cur_net = "no-network"
                continue
            if cur_net is not None:
                fallbacks.append(f"dropped_networkProfile ({clean_err})")
                cur_net = None
                continue
            break

        if not build_id:
            raise RuntimeError(f"Failed to start BrowserStack {plat} Wave 18 build for {devs}")

        print(f"[poll]   {plat} batch {b_idx} build_id={build_id}", flush=True)
        t0 = time.time()
        build_json: Dict[str, Any] = {}
        while True:
            time.sleep(10)
            _, bs_body = wave9._curl_call(
                "GET", f"{api_base}/builds/{build_id}", user, key, timeout=60
            )
            build_json = json.loads(bs_body) if bs_body.strip() else {}
            st = str(build_json.get("status", "")).lower()
            if st in ("passed", "failed", "error", "timedout", "done"):
                break
            if time.time() - t0 > 1500:
                build_json["status"] = "timedout"
                break

        b_status = str(build_json.get("status") or "unknown")
        print(
            f"[done]   {plat} batch {b_idx} build_id={build_id} status={b_status}",
            flush=True,
        )
        dash_url = f"https://app-automate.browserstack.com/dashboard/v2/builds/{build_id}"
        builds.append(
            {
                "batch": b_idx,
                "platform": plat,
                "build_id": build_id,
                "dashboard_url": dash_url,
                "status": b_status,
                "devices": list(used_payload.get("devices") or devs),
                "capability_fallbacks": fallbacks,
            }
        )

        for sess in wave9._extract_build_sessions(build_json):
            raw_dev = str(sess.get("device") or "")
            sid = str(sess.get("session_id") or "")
            slot = wave9._match_slot_for_device(raw_dev, batch_slots)
            dkey = str(slot.get("resolved_device") or raw_dev)
            dev_dir = output_dir / f"{plat}_{wave9.slugify(dkey)}"
            shots_dir = dev_dir / "screenshots"
            shots_dir.mkdir(parents=True, exist_ok=True)
            for old_png in shots_dir.glob("*.png"):
                old_png.unlink()

            detail: Dict[str, Any] = {}
            if sid:
                cd, dbody = wave9._curl_call(
                    "GET",
                    f"{api_base}/builds/{build_id}/sessions/{sid}",
                    user,
                    key,
                    timeout=90,
                )
                detail = json.loads(dbody) if cd == 200 and dbody.strip() else {}
                sanitized_detail = sanitize_wave18_text(json.dumps(detail, indent=2), user, key)
                (dev_dir / "session_detail.json").write_text(
                    sanitized_detail + newline,
                    encoding="utf-8",
                )

            tcs = wave9._iter_session_testcases(detail)
            tc_pass = sum(
                1 for tc in tcs if str(tc.get("status", "")).lower() == "passed"
            )
            sess_status = str(
                detail.get("status")
                or (sess.get("info") or {}).get("status")
                or b_status
            ).lower()
            if sess_status == "done" and tcs:
                sess_status = "passed" if tc_pass == len(tcs) else "failed"

            log_texts = wave9._collect_session_logs(
                api_base, plat, build_id, sid, detail, tcs, dev_dir, user, key
            )
            prelim_parsed = parse_wave18_logs(log_texts, is_ipad_slot=False)

            pulled_shots: List[pathlib.Path] = []
            direct_urls: List[str] = []
            video_url = detail.get("video") or detail.get("video_url")
            for tc in tcs:
                if not video_url and isinstance(tc.get("video"), str):
                    video_url = tc["video"].split("#")[0]
                if isinstance(tc.get("screenshots"), list):
                    for su in tc["screenshots"]:
                        if isinstance(su, str) and su.startswith("http"):
                            direct_urls.append(su)

            recs_m = list(prelim_parsed.get("receipts") or [])
            first_milestones = (
                [m for m in (recs_m[0].get("milestones") or []) if isinstance(m, Mapping)]
                if recs_m
                else []
            )
            if plat == "ios" and direct_urls and first_milestones:
                pulled_shots.extend(
                    _try_promote_ios_direct_attachments(
                        direct_urls, first_milestones, shots_dir, user, key
                    )
                )

            mp4_path: Optional[pathlib.Path] = None
            if isinstance(video_url, str) and video_url.startswith("http"):
                clean_video_url = video_url.split("#")[0]
                cand_mp4 = dev_dir / "session_video.mp4"
                got_mp4 = False
                for _ in range(5):
                    if (
                        wave9._download_asset(clean_video_url, cand_mp4, user, key)
                        and cand_mp4.stat().st_size >= 4096
                    ):
                        got_mp4 = True
                        break
                    time.sleep(3.5)
                if got_mp4:
                    mp4_path = cand_mp4
                    dur = wave9._probe_video_duration(mp4_path)
                    if len(pulled_shots) < len(EXPECTED_WAVE18_MILESTONES) and any(
                        r.get("milestones") for r in recs_m
                    ):
                        pulled_shots = extract_wave18_named_frames(
                            mp4_path,
                            tcs,
                            recs_m,
                            shots_dir,
                            dur,
                            crop_pillarbox=(plat == "android"),
                        )

            sess_dur_sec = _parse_optional_duration_sec(
                detail.get("duration")
                if detail.get("duration") is not None
                else (sess.get("info") or {}).get("duration")
            )
            rec_entry, v_manifest = _evaluate_device_artifacts(
                slot=slot,
                device_key=dkey,
                build_id=build_id,
                session_id=sid,
                dashboard_url=dash_url,
                initial_status=sess_status,
                tcs=tcs,
                log_texts=log_texts,
                pulled_shots=pulled_shots,
                mp4_path=mp4_path,
                frames_dir=dev_dir / "video_frames",
                sample_fps=sample_fps,
                max_frames=max_frames,
                session_duration_sec=sess_dur_sec,
            )
            if v_manifest is not None:
                v_copy = dict(v_manifest)
                v_copy["slot_id"] = slot.get("slot_id")
                v_copy["device_key"] = dkey
                (dev_dir / FRAME_MANIFEST_FILENAME).write_text(
                    sanitize_wave18_text(json.dumps(v_copy, indent=2), user, key) + newline,
                    encoding="utf-8",
                )
                video_manifests.append(v_copy)

            sanitized_rec = sanitize_wave18_text(json.dumps(rec_entry, indent=2), user, key)
            (dev_dir / "parsed_receipt.json").write_text(
                sanitized_rec + newline,
                encoding="utf-8",
            )
            records.append(rec_entry)

    return builds, records, video_manifests


def _collect_log_digests_from_dir(
    search_dirs: Sequence[pathlib.Path],
    summary: Mapping[str, Any],
) -> List[Dict[str, Any]]:
    digests: List[Dict[str, Any]] = []
    seen_sources: Set[str] = set()
    for dpath in search_dirs:
        if not dpath.is_dir():
            continue
        for fp in sorted(dpath.rglob("*")):
            if not fp.is_file() or fp.is_symlink():
                continue
            if fp.suffix.lower() not in (".log", ".txt"):
                continue
            try:
                raw_bytes = fp.read_bytes()
            except OSError:
                continue
            rel = fp.name
            src_name = f"{fp.parent.name}_{rel}" if fp.parent != dpath else rel
            if src_name in seen_sources:
                continue
            seen_sources.add(src_name)
            text = raw_bytes.decode("utf-8", errors="replace")
            digests.append(
                {
                    "source": src_name,
                    "sha256": hashlib.sha256(raw_bytes).hexdigest(),
                    "byte_len": len(raw_bytes),
                    "line_count": len(text.splitlines()),
                }
            )
    if not digests:
        suites = summary.get("suites")
        if isinstance(suites, Mapping):
            for suite_name, suite_obj in suites.items():
                if isinstance(suite_obj, Mapping) and suite_obj.get("executed_log_sha256"):
                    digests.append(
                        {
                            "source": str(suite_name),
                            "sha256": str(suite_obj["executed_log_sha256"]),
                            "byte_len": 0,
                            "line_count": 0,
                        }
                    )
    return digests


def build_device_tool_receipt(
    summary: Mapping[str, Any],
    *,
    device_action: Optional[str] = None,
    audit_dir: Optional[pathlib.Path] = None,
    output_dir: Optional[pathlib.Path] = None,
    user: str = "",
    key: str = "",
) -> Dict[str, Any]:
    """Build a scrubbed `selfware-device-tool-receipt/1.0` JSON object from a Wave 18 summary."""
    trust_state = str(summary.get("trust_state") or "fail_closed")
    mode = str(summary.get("mode") or "dry_run")
    verification_plane = str(
        summary.get("verification_plane")
        or ("browserstack_cloud" if mode == "live" else "local_fixture_dry_run")
    )
    devices = [d for d in (summary.get("devices") or []) if isinstance(d, Mapping)]
    builds = [b for b in (summary.get("builds") or []) if isinstance(b, Mapping)]

    tool_name = f"device_{device_action}" if device_action else "browserstack_wave18_control_plane"

    build_ids = [str(b.get("build_id")) for b in builds if b.get("build_id")]
    if build_ids:
        run_id = ",".join(build_ids)
    else:
        seed = json.dumps(
            {
                "ts": summary.get("timestamp_utc"),
                "mode": mode,
                "devices": [d.get("slot_id") for d in devices],
            },
            sort_keys=True,
        )
        run_id = "run_" + hashlib.sha256(seed.encode("utf-8")).hexdigest()[:16]

    session_ids = [str(d.get("session_id")) for d in devices if d.get("session_id")]
    if session_ids:
        session_id = ",".join(session_ids)
    elif devices:
        session_id = str(devices[0].get("slot_id") or "local_session")
    else:
        session_id = "local_session"

    if len(devices) == 1:
        device_id = str(devices[0].get("device_key") or devices[0].get("slot_id") or "unknown")
    elif devices:
        device_id = f"multi_device_{len(devices)}"
    else:
        device_id = "unassigned"

    plats = {str(d.get("platform") or "").lower() for d in devices if d.get("platform")}
    if len(plats) == 1:
        platform = next(iter(plats))
    elif not plats:
        platform = "multi"
    else:
        platform = "multi"

    artifact_hashes: List[Dict[str, Any]] = []
    digests_map = summary.get("artifact_sha256_digests")
    if isinstance(digests_map, Mapping):
        for art_key, art_meta in digests_map.items():
            if isinstance(art_meta, Mapping) and art_meta.get("sha256"):
                artifact_hashes.append(
                    {
                        "artifact_key": str(art_key),
                        "kind": str(art_meta.get("kind") or "file"),
                        "size_bytes": int(art_meta.get("size_bytes") or 0),
                        "sha256": str(art_meta["sha256"]),
                    }
                )
    for d in devices:
        slot_id = str(d.get("slot_id") or "device")
        for shot_audit in d.get("screenshot_audits") or []:
            if isinstance(shot_audit, Mapping) and shot_audit.get("sha256"):
                shot_path = pathlib.Path(str(shot_audit.get("path") or ""))
                shot_size = shot_path.stat().st_size if shot_path.is_file() else 0
                artifact_hashes.append(
                    {
                        "artifact_key": f"screenshot:{slot_id}:{shot_audit.get('name')}",
                        "kind": "screenshot_png",
                        "size_bytes": int(shot_size),
                        "sha256": str(shot_audit["sha256"]),
                    }
                )
    board_meta = summary.get("master_contact_sheet")
    if isinstance(board_meta, Mapping) and board_meta.get("sha256"):
        artifact_hashes.append(
            {
                "artifact_key": "master_contact_sheet",
                "kind": "screenshot_png",
                "size_bytes": int(board_meta.get("size_bytes") or 0),
                "sha256": str(board_meta["sha256"]),
            }
        )

    search_dirs: List[pathlib.Path] = []
    if audit_dir is not None:
        search_dirs.append(audit_dir)
    if output_dir is not None:
        search_dirs.append(output_dir)
    log_digests = _collect_log_digests_from_dir(search_dirs, summary)

    violations: List[str] = []
    for d in devices:
        for v in d.get("violations") or []:
            violations.append(f"{d.get('slot_id')}:{v}")

    any_video_clipped = any(
        bool(d.get("video_clipped"))
        or bool((d.get("video_inspection") or {}).get("video_clipped"))
        for d in devices
    )
    video_ratios: List[float] = []
    for d in devices:
        r_val = d.get("video_duration_ratio")
        if r_val is None and isinstance(d.get("video_inspection"), Mapping):
            r_val = d["video_inspection"].get("video_duration_ratio")
        if isinstance(r_val, (int, float)) and not isinstance(r_val, bool):
            video_ratios.append(float(r_val))
    min_video_duration_ratio: Optional[float] = (
        round(min(video_ratios), 4) if video_ratios else None
    )
    if any_video_clipped and not any("video_clipped" in v for v in violations):
        violations.append("video_clipped_detected")

    # AGENTS.md Rule 3: NEVER mark dry_run_plan_only as passed=True; fail closed if video_clipped.
    if trust_state == "dry_run_plan_only" or any_video_clipped:
        passed = False
    else:
        passed = bool(
            trust_state in ("local_audit_verified", "live_real_device_verified")
            and not violations
        )

    dom_assertions_count = sum(
        sum(1 for v in a.values() if v is True)
        for d in devices
        for a in [d.get("assertions")]
        if isinstance(a, Mapping)
    )
    dom_passed = bool(
        passed
        and len(devices) > 0
        and dom_assertions_count > 0
        and all(
            d.get("all_wave18_assertions_verified") is True
            and isinstance(a, Mapping)
            and len(a) > 0
            and all(v is True for v in a.values())
            for d in devices
            for a in [d.get("assertions")]
        )
    )
    visual_passed = bool(
        passed
        and not any_video_clipped
        and devices
        and int(summary.get("total_healthy_frames") or 0) > 0
        and all(
            int(d.get("healthy_frames_count") or 0) > 0
            and not bool(d.get("frozen_ui_detected"))
            and not bool(d.get("video_clipped"))
            and not bool((d.get("video_inspection") or {}).get("video_clipped"))
            for d in devices
        )
    )

    cloud_egress_bytes = int(summary.get("cloud_egress_bytes") or 0)
    payload: Dict[str, Any] = {
        "device_action": device_action,
        "mode": mode,
        "devices_total": int(summary.get("devices_total") or 0),
        "devices_passing": int(summary.get("devices_passing") or 0),
        "devices_zero_egress_verified": int(summary.get("devices_zero_egress_verified") or 0),
        "total_screenshots_pulled": int(summary.get("total_screenshots_pulled") or 0),
        "total_healthy_frames": int(summary.get("total_healthy_frames") or 0),
        "ipad_findings_abc_verified": summary.get("ipad_findings_abc_verified"),
        "sessions": summary.get("sessions") or [],
        "dom_passed": dom_passed,
        "visual_passed": visual_passed,
        "dom_assertions_count": dom_assertions_count,
        "video_clipped": any_video_clipped,
        "video_duration_ratio": min_video_duration_ratio,
    }
    if device_action == "visual_diff":
        payload["frame_audits"] = [
            {
                "slot_id": d.get("slot_id"),
                "healthy_frames_count": d.get("healthy_frames_count"),
                "frozen_ui_detected": d.get("frozen_ui_detected"),
                "luminance_span": d.get("luminance_span"),
                "video_clipped": bool(
                    d.get("video_clipped")
                    or (d.get("video_inspection") or {}).get("video_clipped")
                ),
                "video_duration_ratio": (
                    d.get("video_duration_ratio")
                    if d.get("video_duration_ratio") is not None
                    else (d.get("video_inspection") or {}).get("video_duration_ratio")
                ),
            }
            for d in devices
        ]
    elif device_action == "dom_inspect":
        payload["assertions"] = [
            {
                "slot_id": d.get("slot_id"),
                "all_wave18_assertions_verified": d.get("all_wave18_assertions_verified"),
                "assertions": d.get("assertions") or {},
            }
            for d in devices
        ]

    receipt = {
        "schema_version": RECEIPT_SCHEMA_VERSION,
        "tool_name": tool_name,
        "run_id": run_id,
        "session_id": session_id,
        "device_id": device_id,
        "platform": platform,
        "verification_plane": verification_plane,
        "trust_state": trust_state,
        "passed": passed,
        "artifact_hashes": artifact_hashes,
        "log_digests": log_digests,
        "cloud_egress_bytes": cloud_egress_bytes,
        "timestamp_utc": str(
            summary.get("timestamp_utc")
            or dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
        ),
        "violations": violations,
        "payload": payload,
    }
    return sanitize_wave18_obj(receipt, user=user, key=key)


def parse_args(argv: Optional[Sequence[str]] = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dry-run", action="store_true")
    parser.add_argument("--allow-unverified", action="store_true")
    parser.add_argument("--resolve-live-catalog", action="store_true")
    parser.add_argument("--catalog-file", type=pathlib.Path, default=None)
    parser.add_argument("--audit-dir", type=pathlib.Path, default=None)
    parser.add_argument("--inspect-video", type=pathlib.Path, default=None)
    parser.add_argument("--session-duration-sec", type=float, default=None)
    parser.add_argument("--sample-fps", type=float, default=1.0)
    parser.add_argument("--max-frames", type=int, default=60)
    parser.add_argument("--live", action="store_true")
    parser.add_argument("--execute-android", action="store_true")
    parser.add_argument("--execute-ios", action="store_true")
    parser.add_argument("--execute-all", action="store_true")
    parser.add_argument("--preserve-passing", action="store_true")
    parser.add_argument("--slots", type=str, default="")
    parser.add_argument("--exclude-devices", type=str, default="")
    parser.add_argument(
        "--no-network-profile",
        action="store_true",
        help="Omit BrowserStack networkProfile (needed on iOS 18.6+ and iPads).",
    )
    parser.add_argument("--batch-size", type=int, default=MAX_CONCURRENT_SESSIONS)
    parser.add_argument("--android-apk", type=pathlib.Path, default=DEFAULT_ANDROID_APK)
    parser.add_argument("--android-test-apk", type=pathlib.Path, default=DEFAULT_ANDROID_TEST_APK)
    parser.add_argument("--ios-ipa", type=pathlib.Path, default=DEFAULT_IOS_IPA)
    parser.add_argument("--ios-runner-zip", type=pathlib.Path, default=DEFAULT_IOS_RUNNER_ZIP)
    parser.add_argument("--xcframework", type=pathlib.Path, default=DEFAULT_XCFRAMEWORK)
    parser.add_argument("--output-dir", type=pathlib.Path, default=DEFAULT_OUTPUT_DIR)
    parser.add_argument("--mcp-config", type=pathlib.Path, default=None)
    parser.add_argument(
        "--emit-receipt-json",
        action="store_true",
        help="Emit strictly one scrubbed JSON receipt object on stdout and route progress to stderr.",
    )
    parser.add_argument(
        "--device-action",
        choices=DEVICE_ACTIONS,
        default=None,
        help="Optional device-loop tool action (deploy, capture, dom_inspect, visual_diff, logs).",
    )
    parser.add_argument(
        "--opt-in-cloud",
        action="store_true",
        help="Explicitly opt into BrowserStack cloud execution for --live/--execute-*.",
    )
    return parser.parse_args(argv)


def _emit_receipt_stdout(
    stream: Any,
    payload: Mapping[str, Any],
    *,
    user: str = "",
    key: str = "",
) -> None:
    scrubbed = sanitize_wave18_obj(dict(payload), user=user, key=key)
    stream.write(sanitize_wave18_text(json.dumps(scrubbed, sort_keys=True), user=user, key=key) + "\n")
    stream.flush()


def main(argv: Optional[Sequence[str]] = None) -> int:
    args = parse_args(argv)
    real_stdout = sys.stdout
    emit_json = bool(args.emit_receipt_json)
    newline = "\n"
    active_creds: List[str] = ["", ""]

    def _run_inner() -> int:
        batch_size = clamp_batch_size(args.batch_size)
        args.output_dir.mkdir(parents=True, exist_ok=True)

        run_all = bool(args.live or args.execute_all)
        run_android = bool(args.execute_android or run_all)
        run_ios = bool(args.execute_ios or run_all)
        cloud_requested = bool((run_android or run_ios) and not args.dry_run and args.audit_dir is None)

        if cloud_requested and (emit_json or args.device_action is not None) and not args.opt_in_cloud:
            ts = dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
            tool_name = (
                f"device_{args.device_action}"
                if args.device_action
                else "browserstack_wave18_control_plane"
            )
            err_payload = {
                "ok": False,
                "error": "browserstack_opt_in_required",
                "message": "BrowserStack cloud execution (--live/--execute-*) requires explicit --opt-in-cloud.",
                "schema_version": RECEIPT_SCHEMA_VERSION,
                "tool_name": tool_name,
                "run_id": "run_opt_in_blocked",
                "session_id": "blocked",
                "device_id": "blocked",
                "platform": "multi",
                "verification_plane": "local_fixture_dry_run",
                "trust_state": "opt_in_required_blocked",
                "passed": False,
                "artifact_hashes": [],
                "log_digests": [],
                "cloud_egress_bytes": 0,
                "timestamp_utc": ts,
                "violations": ["browserstack_opt_in_required"],
                "payload": {"device_action": args.device_action},
            }
            if emit_json:
                _emit_receipt_stdout(real_stdout, err_payload)
            else:
                _emit_progress(json.dumps(err_payload), use_stderr=True)
            return 2

        if args.audit_dir is not None:
            summary, _ = run_audit_dir_mode(
                args.audit_dir,
                args.output_dir,
                inspect_video=args.inspect_video,
                sample_fps=args.sample_fps,
                max_frames=args.max_frames,
                session_duration_sec=args.session_duration_sec,
                android_apk=args.android_apk,
                android_test_apk=args.android_test_apk,
                ios_ipa=args.ios_ipa,
                ios_runner_zip=args.ios_runner_zip,
                xcframework=args.xcframework,
            )
            _emit_progress(
                f"[audit] trust_state={summary['trust_state']} "
                f"devices={summary['devices_passing']}/{summary['devices_total']} "
                f"frames={summary['total_screenshots_pulled']}",
                use_stderr=emit_json,
            )
            if emit_json:
                receipt = build_device_tool_receipt(
                    summary,
                    device_action=args.device_action,
                    audit_dir=args.audit_dir,
                    output_dir=args.output_dir,
                )
                _emit_receipt_stdout(real_stdout, receipt)
            return 0 if summary["trust_state"] == "local_audit_verified" else 1

        if args.inspect_video is not None and not (
            args.dry_run or args.live or args.execute_all or args.execute_android or args.execute_ios
        ):
            manifest = sanitize_wave18_obj(
                inspect_video_frame_by_frame(
                    args.inspect_video,
                    sample_fps=args.sample_fps,
                    max_frames=args.max_frames,
                    frames_dir=args.output_dir / "video_frames",
                    session_duration_sec=args.session_duration_sec,
                )
            )
            (args.output_dir / FRAME_MANIFEST_FILENAME).write_text(
                sanitize_wave18_text(json.dumps(manifest, indent=2)) + newline,
                encoding="utf-8",
            )
            _emit_progress(
                f"[video] frames={manifest['frames_extracted_count']} "
                f"healthy={manifest['all_frames_healthy']} "
                f"frozen={manifest['frozen_ui_detected']} "
                f"clipped={manifest['video_clipped']}",
                use_stderr=emit_json,
            )
            if emit_json:
                vid_clipped = bool(manifest.get("video_clipped"))
                vid_ok = bool(manifest.get("all_frames_healthy")) and not vid_clipped
                vid_sha = (
                    _sha256_regular_file(args.inspect_video)[0]
                    if args.inspect_video.is_file()
                    else ""
                )
                vid_size = args.inspect_video.stat().st_size if args.inspect_video.is_file() else 0
                receipt = {
                    "schema_version": RECEIPT_SCHEMA_VERSION,
                    "tool_name": (
                        f"device_{args.device_action}"
                        if args.device_action
                        else "browserstack_wave18_control_plane"
                    ),
                    "run_id": "run_video_" + (vid_sha[:12] if vid_sha else "missing"),
                    "session_id": "local_video_inspect",
                    "device_id": "local_video",
                    "platform": "multi",
                    "verification_plane": "local_fixture_dry_run",
                    "trust_state": "local_audit_verified" if vid_ok else "fail_closed",
                    "passed": vid_ok,
                    "artifact_hashes": (
                        [
                            {
                                "artifact_key": "inspect_video",
                                "kind": "file",
                                "size_bytes": int(vid_size),
                                "sha256": vid_sha,
                            }
                        ]
                        if vid_sha
                        else []
                    ),
                    "log_digests": [],
                    "cloud_egress_bytes": 0,
                    "timestamp_utc": str(
                        manifest.get("timestamp_utc")
                        or dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
                    ),
                    "violations": list(manifest.get("violations") or []),
                    "payload": {
                        "device_action": args.device_action,
                        "frames_extracted_count": manifest.get("frames_extracted_count"),
                        "all_frames_healthy": vid_ok,
                        "visual_passed": vid_ok,
                        "frozen_ui_detected": manifest.get("frozen_ui_detected"),
                        "video_clipped": vid_clipped,
                        "video_duration_ratio": manifest.get("video_duration_ratio"),
                    },
                }
                _emit_receipt_stdout(real_stdout, receipt)
            return 0 if (manifest["all_frames_healthy"] and not manifest.get("video_clipped")) else 1

        slot_filter = {s.strip() for s in str(args.slots or "").split(",") if s.strip()}

        detailed_digests, canonical_artifacts = collect_wave18_artifact_digests(
            android_apk=args.android_apk,
            android_test_apk=args.android_test_apk,
            ios_ipa=args.ios_ipa,
            ios_runner_zip=args.ios_runner_zip,
            xcframework=args.xcframework,
        )

        if args.dry_run or not (run_android or run_ios):
            selected_dry = [
                s for s in WAVE18_SLOTS if not slot_filter or s.slot_id in slot_filter
            ]
            catalog_dry: Optional[List[wave9.CatalogDevice]] = None
            catalog_source = "offline_plan"
            if args.catalog_file is not None:
                raw_cat = json.loads(args.catalog_file.read_text(encoding="utf-8"))
                catalog_dry = wave9.parse_devices_catalog(raw_cat)
                catalog_source = f"offline_file:{args.catalog_file}"
            elif args.resolve_live_catalog:
                try:
                    cfg_paths = (args.mcp_config,) if args.mcp_config else tour.DEFAULT_MCP_CONFIG_PATHS
                    user, key = wave12.load_browserstack_credentials(cfg_paths, allow_mcp_fallback=True)
                    catalog_dry, catalog_source = wave9.fetch_devices_live(user, key)
                except Exception:
                    if not args.allow_unverified:
                        raise
                    catalog_dry = None
                    catalog_source = "offline_fallback_allow_unverified"

            resolved_dry = resolve_wave18_slots(
                selected_dry,
                catalog_dry,
                allow_unverified=True if catalog_dry is None else bool(args.allow_unverified),
            )
            batch_plan = {
                "android_batches": [
                    [str(s.get("resolved_device")) for s in b]
                    for b in plan_wave18_batches(resolved_dry, "android", batch_size=batch_size)
                ],
                "ios_batches": [
                    [str(s.get("resolved_device")) for s in b]
                    for b in plan_wave18_batches(resolved_dry, "ios", batch_size=batch_size)
                ],
            }
            dry_records = [
                {
                    "slot_id": r["slot_id"],
                    "platform": r["platform"],
                    "role": r["role"],
                    "form_factor": r["form_factor"],
                    "device_group": r["device_group"],
                    "device_key": r["resolved_device"],
                    "session_status": "planned",
                    "zero_egress_verified": False,
                    "all_wave18_assertions_verified": False,
                    "ipad_findings_abc_verified": None,
                    "named_wave18_frames_count": 0,
                    "healthy_frames_count": 0,
                    "screenshot_paths": [],
                }
                for r in resolved_dry
            ]
            board_meta = render_wave18_master_board(
                dry_records,
                args.output_dir / MASTER_BOARD_FILENAME,
                mode="dry_run",
            )
            summary = sanitize_wave18_obj(
                build_wave18_summary(
                    mode="dry_run",
                    batch_size=batch_size,
                    resolved_slots=resolved_dry,
                    builds=[],
                    records=dry_records,
                    artifact_sha256_digests=detailed_digests,
                    canonical_artifacts=canonical_artifacts,
                    catalog_source=catalog_source,
                    master_board_meta=board_meta,
                    batch_plan=batch_plan,
                )
            )
            (args.output_dir / "summary.json").write_text(
                sanitize_wave18_text(json.dumps(summary, indent=2)) + newline,
                encoding="utf-8",
            )
            (args.output_dir / "report.md").write_text(
                sanitize_wave18_text(render_wave18_report_markdown(summary)) + newline,
                encoding="utf-8",
            )
            if emit_json:
                receipt = build_device_tool_receipt(
                    summary,
                    device_action=args.device_action,
                    output_dir=args.output_dir,
                )
                _emit_receipt_stdout(real_stdout, receipt)
            return 0

        cfg_paths = (args.mcp_config,) if args.mcp_config else tour.DEFAULT_MCP_CONFIG_PATHS
        user, key = wave12.load_browserstack_credentials(cfg_paths, allow_mcp_fallback=True)
        active_creds[0] = user
        active_creds[1] = key
        preflight_queue = check_browserstack_queue_quiescent(user, key, wait_timeout_sec=180.0)
        _emit_progress(
            f"[preflight] BrowserStack queue quiescent={preflight_queue['quiescent']} "
            f"running_or_queued={preflight_queue['running_or_queued_count']}",
            use_stderr=emit_json,
        )
        if not preflight_queue["quiescent"]:
            raise RuntimeError(
                "BrowserStack queue is not empty; refusing to launch concurrent sessions."
            )

        catalog, catalog_source = wave9.fetch_devices_live(user, key)
        excluded_norm = {
            wave9.normalize_device_key(x)
            for x in str(args.exclude_devices or "").split(",")
            if x.strip()
        }
        if excluded_norm:
            catalog = [
                d
                for d in catalog
                if wave9.normalize_device_key(d.device_key) not in excluded_norm
            ]

        existing_records: Dict[str, Dict[str, Any]] = {}
        existing_builds: List[Dict[str, Any]] = []
        existing_resolutions: Dict[str, Dict[str, Any]] = {}
        sum_fp = args.output_dir / "summary.json"
        if args.preserve_passing and sum_fp.is_file():
            try:
                prev = json.loads(sum_fp.read_text(encoding="utf-8"))
                for res_row in prev.get("device_resolution") or []:
                    if isinstance(res_row, dict) and res_row.get("slot_id"):
                        existing_resolutions[str(res_row["slot_id"])] = res_row
                for rec in prev.get("devices") or []:
                    is_ipad = (
                        str(rec.get("platform") or "").lower() == "ios"
                        and str(rec.get("form_factor") or "").lower() == "tablet"
                    )
                    ipad_ok = (not is_ipad) or (rec.get("ipad_findings_abc_verified") is True)
                    if (
                        isinstance(rec, dict)
                        and rec.get("slot_id")
                        and rec.get("session_status") == "passed"
                        and rec.get("zero_egress_verified") is True
                        and rec.get("all_wave18_assertions_verified") is True
                        and ipad_ok
                        and int(rec.get("named_wave18_frames_count") or 0)
                        == len(EXPECTED_WAVE18_MILESTONES)
                    ):
                        existing_records[str(rec["slot_id"])] = rec
                preserved_build_ids = {
                    str(r.get("build_id")) for r in existing_records.values() if r.get("build_id")
                }
                existing_builds = [
                    b
                    for b in (prev.get("builds") or [])
                    if isinstance(b, dict) and str(b.get("build_id")) in preserved_build_ids
                ]
            except (OSError, ValueError):
                pass

        selected = [
            s
            for s in WAVE18_SLOTS
            if ((s.platform == "android" and run_android) or (s.platform == "ios" and run_ios))
            and (not slot_filter or s.slot_id in slot_filter)
            and s.slot_id not in existing_records
        ]
        resolved = (
            resolve_wave18_slots(selected, catalog, allow_unverified=False) if selected else []
        )

        new_builds: List[Dict[str, Any]] = []
        new_records: List[Dict[str, Any]] = []
        video_manifests: List[Dict[str, Any]] = []
        for _, prec in existing_records.items():
            plat_p = str(prec.get("platform") or "").lower()
            dkey_p = str(prec.get("device_key") or "")
            if plat_p and dkey_p:
                vm_fp = args.output_dir / f"{plat_p}_{wave9.slugify(dkey_p)}" / FRAME_MANIFEST_FILENAME
                if vm_fp.is_file():
                    try:
                        vm_data = json.loads(vm_fp.read_text(encoding="utf-8"))
                        if isinstance(vm_data, dict):
                            video_manifests.append(vm_data)
                    except (OSError, ValueError):
                        pass

        if run_android and any(s.get("platform") == "android" for s in resolved):
            b_a, r_a, vm_a = _execute_platform(
                platform="android",
                app_artifact=args.android_apk,
                test_artifact=args.android_test_apk,
                resolved_slots=resolved,
                output_dir=args.output_dir,
                user=user,
                key=key,
                batch_size=batch_size,
                omit_network_profile=bool(args.no_network_profile),
                sample_fps=args.sample_fps,
                max_frames=args.max_frames,
            )
            new_builds.extend(b_a)
            new_records.extend(r_a)
            video_manifests.extend(vm_a)

        if run_ios and any(s.get("platform") == "ios" for s in resolved):
            b_i, r_i, vm_i = _execute_platform(
                platform="ios",
                app_artifact=args.ios_ipa,
                test_artifact=args.ios_runner_zip,
                resolved_slots=resolved,
                output_dir=args.output_dir,
                user=user,
                key=key,
                batch_size=batch_size,
                omit_network_profile=bool(args.no_network_profile),
                sample_fps=args.sample_fps,
                max_frames=args.max_frames,
            )
            new_builds.extend(b_i)
            new_records.extend(r_i)
            video_manifests.extend(vm_i)

        merged_by_slot = dict(existing_records)
        for rec in new_records:
            merged_by_slot[str(rec["slot_id"])] = rec
        ordered_recs = [
            merged_by_slot[s.slot_id] for s in WAVE18_SLOTS if s.slot_id in merged_by_slot
        ]

        merged_res_by_slot = dict(existing_resolutions)
        for res_row in resolved:
            merged_res_by_slot[str(res_row["slot_id"])] = dict(res_row)
        ordered_res = [
            merged_res_by_slot[s.slot_id]
            for s in WAVE18_SLOTS
            if s.slot_id in merged_res_by_slot
        ]

        if video_manifests:
            top_vm = {
                "schema_version": SCHEMA_VERSION,
                "timestamp_utc": dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
                "videos_count": len(video_manifests),
                "all_frames_healthy": all(vm.get("all_frames_healthy") for vm in video_manifests),
                "frozen_ui_detected": any(vm.get("frozen_ui_detected") for vm in video_manifests),
                "video_clipped": any(vm.get("video_clipped") for vm in video_manifests),
                "videos": video_manifests,
            }
            (args.output_dir / FRAME_MANIFEST_FILENAME).write_text(
                sanitize_wave18_text(json.dumps(top_vm, indent=2), user, key) + newline,
                encoding="utf-8",
            )

        detailed_digests, canonical_artifacts = collect_wave18_artifact_digests(
            android_apk=args.android_apk,
            android_test_apk=args.android_test_apk,
            ios_ipa=args.ios_ipa,
            ios_runner_zip=args.ios_runner_zip,
            xcframework=args.xcframework,
        )
        board_meta = render_wave18_master_board(
            ordered_recs,
            args.output_dir / MASTER_BOARD_FILENAME,
            mode="live",
        )
        summary = sanitize_wave18_obj(
            build_wave18_summary(
                mode="live",
                batch_size=batch_size,
                resolved_slots=ordered_res,
                builds=existing_builds + new_builds,
                records=ordered_recs,
                artifact_sha256_digests=detailed_digests,
                canonical_artifacts=canonical_artifacts,
                catalog_source=catalog_source,
                master_board_meta=board_meta,
                preflight_queue_check=preflight_queue,
            ),
            user=user,
            key=key,
        )
        sanitized_summary = sanitize_wave18_text(json.dumps(summary, indent=2), user, key)
        (args.output_dir / "summary.json").write_text(
            sanitized_summary + newline,
            encoding="utf-8",
        )
        sanitized_report = sanitize_wave18_text(render_wave18_report_markdown(summary), user, key)
        (args.output_dir / "report.md").write_text(
            sanitized_report + newline,
            encoding="utf-8",
        )

        passing = summary["devices_passing"]
        tot = summary["devices_total"]
        zero_eg = summary["devices_zero_egress_verified"]
        frames = summary["total_screenshots_pulled"]
        trust = summary["trust_state"]
        _emit_progress(
            f"[complete] trust_state={trust} {passing}/{tot} PASS | frames={frames}/24 | "
            f"ipad_abc={summary['ipad_findings_abc_verified']} | 0 B egress {zero_eg}/{tot}",
            use_stderr=emit_json,
        )
        if emit_json:
            receipt = build_device_tool_receipt(
                summary,
                device_action=args.device_action,
                output_dir=args.output_dir,
                user=user,
                key=key,
            )
            _emit_receipt_stdout(real_stdout, receipt)
        return 0 if trust == "live_real_device_verified" else 1

    if emit_json:
        try:
            with contextlib.redirect_stdout(sys.stderr):
                return _run_inner()
        except Exception as exc:
            err_user, err_key = active_creds[0], active_creds[1]
            if not err_user and not err_key:
                try:
                    cfg_paths = (
                        (args.mcp_config,) if args.mcp_config else tour.DEFAULT_MCP_CONFIG_PATHS
                    )
                    err_user, err_key = wave12.load_browserstack_credentials(
                        cfg_paths, allow_mcp_fallback=True
                    )
                except Exception:
                    err_user, err_key = "", ""
            err_msg = sanitize_wave18_text(str(exc), user=err_user, key=err_key)
            err_receipt = {
                "ok": False,
                "error": "control_plane_execution_failed",
                "message": err_msg,
                "schema_version": RECEIPT_SCHEMA_VERSION,
                "tool_name": (
                    f"device_{args.device_action}"
                    if args.device_action
                    else "browserstack_wave18_control_plane"
                ),
                "run_id": "run_error",
                "session_id": "error",
                "device_id": "unknown",
                "platform": "multi",
                "verification_plane": "local_fixture_dry_run",
                "trust_state": "fail_closed",
                "passed": False,
                "artifact_hashes": [],
                "log_digests": [],
                "cloud_egress_bytes": 0,
                "timestamp_utc": dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
                "violations": [f"exception:{err_msg}"],
                "payload": {"device_action": args.device_action},
            }
            _emit_receipt_stdout(real_stdout, err_receipt, user=err_user, key=err_key)
            return 1
    return _run_inner()


if __name__ == "__main__":
    raise SystemExit(main())
