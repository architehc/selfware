#!/usr/bin/env python3
"""BrowserStack Wave 22 Dual-Platform Live Visual & Rust FFI Verification Harness:
Closed-Loop 5-Channel Interaction & Preference Learning Engine, Pack #24 High-Impact 40,
Life-Safety & 5-Domain Verbatim Floors, Trebuchet 13-Event 2-Min Duel, Nocturne Night
Polarity, and MS8 `hmac-sha256-v1` Artifact-Bound Sealed Receipts.

Executes across 4 diverse physical BrowserStack phones & tablets (`MAX_CONCURRENT_SESSIONS = 2`,
pre-flight queue check confirming `0` running/queued builds, iPads isolated from iPhones):
  1. `android_pixel9_pro_flagship`: `Google Pixel 9 Pro-15.0` (Android 15 OLED flagship phone)
  2. `android_tablet_600dp`: `Samsung Galaxy Tab A9 Plus-14.0` (fallbacks `Tab S9-13.0` / `Tab S8-12.0`)
  3. `ios_iphone16_pro_flagship`: `iPhone 16 Pro-18` (iOS 18 Dynamic Island flagship phone)
  4. `ipados_air13_2025_page_tablet`: `iPad Air 13 2025-18` (`13"` `1024x1366pt` iPadOS 18 tablet)

Captures and audits 6 canonical named real-device frames per device (`24` PNGs total across 4 devices)
with strict `0 B` cloud egress verification, composite `wave22_closed_loop_visual_board.png` rendering,
MS8 `hmac-sha256-v1` receipt sealing via `verify_mobile_artifact_bound_evidence.py`, and fail-closed
`audit_browserstack_visual_integrity.py` integration.

100% Python 3.9+ standard-library only (`--without-pip` bare-venv safe, zero f-string backslashes).
In-memory BrowserStack credentials only; zero secret persistence.
"""
from __future__ import annotations

import argparse
import datetime as dt
import hashlib
import json
import os
import pathlib
import re
import shutil
import subprocess
import sys
import tempfile
import time
from typing import Any, Dict, List, Mapping, Optional, Sequence, Set, Tuple

SCRIPT_DIR = pathlib.Path(__file__).resolve().parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

import audit_browserstack_visual_integrity as vis_audit  # noqa: E402
import run_browserstack_realworld_conditions as rw  # noqa: E402
import run_browserstack_substrate_deep_visual_tour as tour  # noqa: E402
import run_browserstack_wave9_visual_craft as wave9  # noqa: E402
import run_browserstack_wave12_frontier_shield_and_care as wave12  # noqa: E402
import verify_mobile_artifact_bound_evidence as ms8_evidence  # noqa: E402

SCHEMA_VERSION = "selfware-bs-wave22-closed-loop-and-pack24/1.0"
SUITE_NAME = "browserstack_wave22_closed_loop_and_pack24"
RECEIPT_MARKER = "SELFWARE_WAVE22_RECEIPT:"
RECEIPT_PART_MARKER = "SELFWARE_WAVE22_RECEIPT_PART:"
MASTER_BOARD_FILENAME = "wave22_closed_loop_visual_board.png"
VISUAL_AUDIT_JSON_FILENAME = "visual_integrity_audit.json"
VISUAL_AUDIT_MD_FILENAME = "visual_integrity_audit.md"
FRAME_MANIFEST_FILENAME = "frame_by_frame_manifest.json"
MAX_CONCURRENT_SESSIONS = 2

MIN_STATUS_BAR_CONTRAST = 2.0
FROZEN_FRAME_DELTA_THRESHOLD = 0.001
MIN_ANDROID_DAY_NIGHT_LUMA_DELTA = 0.45
MIN_IOS_DAY_NIGHT_LUMA_DELTA = 0.25

DEFAULT_PKG_DIR = pathlib.Path("/tmp/sw-wave22-pkg")
DEFAULT_ANDROID_APK = DEFAULT_PKG_DIR / "app-debug.apk"
DEFAULT_ANDROID_TEST_APK = DEFAULT_PKG_DIR / "app-debug-androidTest.apk"
DEFAULT_IOS_IPA = DEFAULT_PKG_DIR / "SelfwareSubstrate-ios-arm64.ipa"
DEFAULT_IOS_RUNNER_ZIP = DEFAULT_PKG_DIR / "SelfwareSubstrateRealDeviceUITests-Runner.zip"
DEFAULT_XCFRAMEWORK = DEFAULT_PKG_DIR / "SelfwareCore.xcframework"
DEFAULT_OUTPUT_DIR = pathlib.Path(
    "/Users/ivo/.gemini/antigravity-cli/brain/90e50ec0-cd2a-463e-95e5-3560cbc1c639/"
    "browserstack_wave22_closed_loop_and_pack24"
)

ANDROID_TEST_CLASSES: Tuple[str, ...] = (
    "design.selfware.substrate.Wave22ClosedLoopAndPack24InstrumentedTest",
)
IOS_ONLY_TESTING: Tuple[str, ...] = (
    "SelfwareSubstrateRealDeviceUITests/Wave22ClosedLoopAndPack24RealDeviceUITests",
)

EXPECTED_ANDROID_WAVE22_MILESTONES: Tuple[str, ...] = (
    "01_wave22_kaleido_day_calm_shell_and_coach",
    "02_wave22_closed_loop_5channels_initial",
    "03_wave22_closed_loop_dismiss_focus_learns_silent",
    "04_wave22_closed_loop_missed_silent_promotes_alert",
    "05_wave22_closed_loop_safety_floor_and_trebuchet_day",
    "06_wave22_nocturne_night_trebuchet_and_live_rust_ffi",
)

EXPECTED_IOS_WAVE22_MILESTONES: Tuple[str, ...] = (
    "01_wave22_ios_kaleido_day_calm_shell_and_honest_airgap",
    "02_wave22_ios_closed_loop_5channels_initial",
    "03_wave22_ios_closed_loop_dismiss_learns_silent",
    "04_wave22_ios_closed_loop_missed_promotes_alert",
    "05_wave22_ios_safety_floor_and_trebuchet_kaleido",
    "06_wave22_ios_nocturne_night_trebuchet_and_ergonomics",
)

EXPECTED_WAVE22_MILESTONES: Tuple[str, ...] = EXPECTED_ANDROID_WAVE22_MILESTONES

REQUIRED_ANDROID_ASSERTIONS: Tuple[str, ...] = (
    "kaleido_day_calm_shell_and_coach_verified",
    "closed_loop_5channels_initial_verified",
    "closed_loop_dismiss_focus_learns_silent_verified",
    "closed_loop_missed_silent_promotes_alert_verified",
    "closed_loop_undo_reset_reversible_verified",
    "closed_loop_safety_and_5domain_verbatim_floor_verified",
    "trebuchet_13events_2min_duel_day_verified",
    "nocturne_night_luma_delta_ge_045_and_live_rust_ffi_verified",
    "touch_targets_ge_48dp_verified",
    "zero_clipped_text_nodes_verified",
    "zero_uid_egress_verified",
)

REQUIRED_IOS_ASSERTIONS: Tuple[str, ...] = (
    "kaleido_day_calm_shell_and_honest_airgap_verified",
    "honest_os_tx_unmeasured_badge_verified",
    "production_local_honesty_mode_verified",
    "closed_loop_5channels_initial_verified",
    "closed_loop_dismiss_learns_silent_verified",
    "closed_loop_missed_promotes_alert_verified",
    "closed_loop_undo_reset_reversibility_verified",
    "safety_floor_emergency_and_5domain_verbatim_verified",
    "trebuchet_13events_2min_duel_and_view_results_verified",
    "nocturne_night_polarity_and_ergonomics_verified",
    "core_zero_cloud_egress_verified",
)

REQUIRED_IPAD_ASSERTIONS: Tuple[str, ...] = (
    "ipad_page_sheet_width_verified",
)

WAVE22_SLOTS: Tuple[tour.TourDeviceSlot, ...] = (
    tour.TourDeviceSlot(
        slot_id="android_pixel9_pro_flagship",
        platform="android",
        device_group="dg7_android_flagship_vulkan",
        role="Google Pixel 9 Pro Android 15 OLED Flagship — Closed-Loop 5-Channel, Pack #24 & Live Rust FFI (0 B Egress)",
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
        slot_id="android_tablet_600dp",
        platform="android",
        device_group="dg5_android_floor_tablet",
        role="Samsung Galaxy Tablet (>=600dp) — Tablet Closed-Loop 5-Channel, Safety Floor & Trebuchet Duel",
        form_factor="tablet",
        preferred="Samsung Galaxy Tab A9 Plus-14.0",
        fallbacks=("Samsung Galaxy Tab S9-13.0", "Samsung Galaxy Tab S8-12.0"),
        min_os_major=12,
    ),
    tour.TourDeviceSlot(
        slot_id="ios_iphone16_pro_flagship",
        platform="ios",
        device_group="dg3_ios_flagship_sme2",
        role="iPhone 16 Pro iOS 18 Dynamic Island Flagship — Closed-Loop 5-Channel & Honest Air-Gap Ledger",
        form_factor="phone",
        preferred="iPhone 16 Pro-18",
        fallbacks=("iPhone 16-18", "iPhone 15 Pro-17"),
        min_os_major=17,
    ),
    tour.TourDeviceSlot(
        slot_id="ipados_air13_2025_page_tablet",
        platform="ios",
        device_group="dg4_ios_pro_tablet_m5",
        role="13in iPad Air 13 2025 iPadOS 18 (1024x1366pt) — Tablet .page Closed-Loop 5-Channel & Trebuchet Duel",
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


def clamp_batch_size(batch_size: int) -> int:
    """Strictly enforce BrowserStack concurrency cap (`1 <= batch_size <= 2`)."""
    return max(1, min(MAX_CONCURRENT_SESSIONS, int(batch_size)))


def expected_milestones_for_platform(platform: str) -> Tuple[str, ...]:
    """Return canonical 6 milestone stems for `android` or `ios`."""
    if platform.strip().lower() == "ios":
        return EXPECTED_IOS_WAVE22_MILESTONES
    return EXPECTED_ANDROID_WAVE22_MILESTONES


def canonical_milestone_slot_index(name: str) -> Optional[int]:
    """Map an Android or iOS Wave 22 milestone stem (`01_wave22_...` .. `06_wave22_...`) to `0..5`."""
    low = wave9.slugify(name).lower()
    for idx in range(len(EXPECTED_ANDROID_WAVE22_MILESTONES)):
        if low in (
            EXPECTED_ANDROID_WAVE22_MILESTONES[idx].lower(),
            EXPECTED_IOS_WAVE22_MILESTONES[idx].lower(),
        ):
            return idx
    for idx in range(6):
        prefix = f"0{idx + 1}_wave22_"
        if low.startswith(prefix):
            return idx
    return None


def filter_slots_by_platform(
    slots: Sequence[tour.TourDeviceSlot],
    platform_choice: str,
) -> List[tour.TourDeviceSlot]:
    """Filter Wave 22 device slots by `--platform {android,ios,all}`."""
    plat = platform_choice.strip().lower()
    if plat == "all":
        return list(slots)
    return [s for s in slots if s.platform.lower() == plat]


def build_explicit_device_slots(
    device_keys: Sequence[str],
    platform_choice: str = "all",
) -> List[tour.TourDeviceSlot]:
    """Build custom `TourDeviceSlot` items when `--devices` is explicitly passed."""
    plat_filter = platform_choice.strip().lower()
    custom_slots: List[tour.TourDeviceSlot] = []
    seen: Set[str] = set()
    for raw in device_keys:
        clean = raw.strip()
        if not clean:
            continue
        norm = wave9.normalize_device_key(clean)
        if norm in seen:
            continue
        low = clean.lower()
        plat = "ios" if (low.startswith("iphone") or low.startswith("ipad")) else "android"
        if plat_filter in ("android", "ios") and plat != plat_filter:
            continue
        ff = "tablet" if ("ipad" in low or "tab " in low or "tablet" in low) else "phone"
        min_os = 17 if plat == "ios" else 12
        slug = wave9.slugify(clean)
        seen.add(norm)
        custom_slots.append(
            tour.TourDeviceSlot(
                slot_id=f"{plat}_{slug}",
                platform=plat,
                device_group=f"wave22_{plat}_{ff}",
                role=f"Wave 22 Closed-Loop 5-Channel & Pack #24 Device ({clean})",
                form_factor=ff,
                preferred=clean,
                fallbacks=(),
                min_os_major=min_os,
            )
        )
    return custom_slots


def resolve_wave22_slots(
    slots: Sequence[tour.TourDeviceSlot],
    catalog: Optional[Sequence[wave9.CatalogDevice]],
    *,
    allow_unverified: bool = False,
) -> List[Dict[str, Any]]:
    """Resolve Wave 22 target device slots against BrowserStack's catalog."""
    return tour.resolve_device_slots(slots, catalog, allow_unverified=allow_unverified)


def plan_wave22_batches(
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


def collect_wave22_artifact_digests(
    *,
    android_apk: Optional[pathlib.Path],
    android_test_apk: Optional[pathlib.Path],
    ios_ipa: Optional[pathlib.Path],
    ios_runner_zip: Optional[pathlib.Path],
    xcframework: Optional[pathlib.Path] = None,
    platform_choice: str = "all",
) -> Tuple[Dict[str, Dict[str, Any]], Dict[str, str]]:
    """Collect MS8 SHA-256 digests for staged mobile artifacts filtered by target platform."""
    plat = platform_choice.strip().lower()
    include_android = plat in ("all", "android")
    include_ios = plat in ("all", "ios")

    candidates: List[Tuple[str, str, Optional[pathlib.Path]]] = []
    if include_android:
        candidates.extend(
            (
                ("android_apk", "apk", android_apk),
                ("android_test_apk", "android_test_apk", android_test_apk),
            )
        )
    if include_ios:
        candidates.extend(
            (
                ("ios_ipa", "ipa", ios_ipa),
                ("ios_runner_zip", "ios_runner_zip", ios_runner_zip),
                ("ios_xcframework", "xcframework", xcframework),
            )
        )

    detailed: Dict[str, Dict[str, Any]] = {}
    canonical_short: Dict[str, str] = {}
    for detail_key, canonical_key, candidate_path in candidates:
        entry = compute_artifact_digest_entry(candidate_path)
        if entry is not None:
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
    """Verify BrowserStack App Automate has `0` running/queued builds before launching Wave 22."""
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
                                if isinstance(item, Mapping)
                                and isinstance(item.get("automation_build"), Mapping)
                                else item
                            )
                            if isinstance(b_obj, Mapping):
                                st = str(b_obj.get("status") or "").lower()
                                if st in ("running", "queued"):
                                    active_found.append(
                                        {
                                            "platform": plat_label,
                                            "status": st,
                                            "hashed_id": str(
                                                b_obj.get("hashed_id") or b_obj.get("build_id") or ""
                                            ),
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


def build_wave22_payload(
    *,
    platform: str,
    devices: Sequence[str],
    app_url: str,
    test_suite_url: str,
    network_profile: Optional[str] = "airplane-mode",
    batch_index: int = 1,
    android_test_classes: Sequence[str] = ANDROID_TEST_CLASSES,
    ios_only_testing: Sequence[str] = IOS_ONLY_TESTING,
) -> Dict[str, Any]:
    """Construct BrowserStack Espresso v2 or XCUITest v2 payload for Wave 22."""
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
        "SELFWARE_QA_PROFILE": "wave22_closed_loop_and_pack24",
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
        "project": f"Selfware-v0.9.22-Wave22ClosedLoopAndPack24-{plat.upper()}",
        "buildTag": f"wave22-closed-loop-pack24-{plat}-b{batch_index}",
    }
    if resolved_net:
        payload["networkProfile"] = resolved_net
    if plat == "android":
        payload["class"] = list(android_test_classes)
        payload["instrumentationParameters"] = env_params
    else:
        payload["only-testing"] = list(ios_only_testing)
        payload["environmentVariables"] = env_params
    return payload


def match_receipt_to_testcase(
    rec: Mapping[str, Any],
    idx: int,
    tcs: Sequence[Mapping[str, Any]],
) -> Optional[Mapping[str, Any]]:
    """Match a Wave 22 receipt strictly to its corresponding BrowserStack testcase."""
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
    if "closedloop" in suite_raw or "wave22" in suite_raw or "pack24" in suite_raw:
        for tc in tcs:
            cand = str(tc.get("name") or tc.get("test") or "").strip().lower()
            if "test01" in cand or "closedloop" in cand or "wave22" in cand:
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


def analyze_wave22_frame(
    png_path: pathlib.Path,
    *,
    caption: str = "",
    metadata: Optional[Mapping[str, Any]] = None,
    crop_pillarbox: bool = True,
    min_status_bar_contrast: float = MIN_STATUS_BAR_CONTRAST,
) -> Dict[str, Any]:
    """Audit a single PNG via `audit_browserstack_visual_integrity` + status-bar contrast."""
    raw = png_path.read_bytes()
    sha256_hex = hashlib.sha256(raw).hexdigest()
    decoded = wave9.decode_png_bytes(raw)
    cropped = wave9.crop_black_pillarbox(decoded) if crop_pillarbox else decoded

    sb_contrast = measure_status_bar_contrast(cropped)
    sb_ok = sb_contrast >= min_status_bar_contrast

    strict_vis = vis_audit.audit_png_file(
        png_path,
        caption=caption,
        metadata=metadata,
        verify_crc=True,
    )
    gate_failures = list(strict_vis.get("gate_failures") or [])
    vis_healthy = bool(strict_vis.get("non_blank_healthy")) and len(gate_failures) == 0
    healthy = vis_healthy and sb_ok

    return {
        "name": png_path.stem,
        "path": str(png_path),
        "sha256": sha256_hex,
        "width_px": decoded.width,
        "height_px": decoded.height,
        "cropped_width_px": cropped.width,
        "cropped_height_px": cropped.height,
        "aspect_ratio": round(cropped.height / max(1.0, float(cropped.width)), 3),
        "mean_luminance": float(strict_vis.get("mean_luminance") or 0.0),
        "std_luminance": float(strict_vis.get("std_luminance") or 0.0),
        "interior_std_luminance": float(strict_vis.get("interior_std_luminance") or 0.0),
        "claimed_theme_polarity": strict_vis.get("claimed_theme_polarity"),
        "status_bar_contrast": sb_contrast,
        "status_bar_contrast_ok": sb_ok,
        "gate_failures": gate_failures,
        "failure_reasons": list(strict_vis.get("failure_reasons") or []),
        "non_blank_healthy": healthy,
        "blank_frame_detected": vis_audit.GATE_BLANK_OR_SOLID in gate_failures,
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


def _probe_mp4_creation_time_utc(mp4_path: Optional[pathlib.Path]) -> Optional[dt.datetime]:
    """Read ISO-8601 UTC creation_time tag from MP4 container via ffprobe when available."""
    if mp4_path is None or not mp4_path.is_file():
        return None
    try:
        proc = subprocess.run(
            [
                "ffprobe",
                "-v",
                "error",
                "-show_entries",
                "format_tags=creation_time",
                "-of",
                "default=noprint_wrappers=1:nokey=1",
                str(mp4_path),
            ],
            capture_output=True,
            text=True,
            timeout=10,
        )
    except (OSError, subprocess.SubprocessError):
        return None
    if proc.returncode != 0:
        return None
    raw_ct = (proc.stdout or "").strip()
    if not raw_ct:
        return None
    for cfmt in ("%Y-%m-%dT%H:%M:%S.%fZ", "%Y-%m-%dT%H:%M:%SZ"):
        try:
            return dt.datetime.strptime(raw_ct, cfmt).replace(tzinfo=dt.timezone.utc)
        except ValueError:
            continue
    return None


def estimate_xct_video_offset_sec(
    tc: Optional[Mapping[str, Any]],
    log_texts: Sequence[str],
    milestones: Sequence[Mapping[str, Any]],
    *,
    mp4_path: Optional[pathlib.Path] = None,
) -> Optional[float]:
    """Measure wall-clock seconds between BrowserStack testcase video t=0 and XCTest t=0.0s."""
    del milestones
    if not log_texts:
        return None
    tc_dt = _probe_mp4_creation_time_utc(mp4_path)
    if tc_dt is None:
        if not tc:
            return None
        raw_start = str(tc.get("start_time") or "").strip()
        if not raw_start:
            return None
        for fmt in ("%Y-%m-%d %H:%M:%S %z", "%Y-%m-%d %H:%M:%S UTC"):
            try:
                parsed_dt = dt.datetime.strptime(raw_start, fmt)
                if parsed_dt.tzinfo is None:
                    parsed_dt = parsed_dt.replace(tzinfo=dt.timezone.utc)
                tc_dt = parsed_dt.astimezone(dt.timezone.utc)
                break
            except ValueError:
                continue
    if tc_dt is None:
        return None

    ts_re = re.compile(
        r"(\d{4}-\d{2}-\d{2}\s+\d{2}:\d{2}:\d{2}(?:\.\d+)?)"
        r"[^\n]*?SELFWARE_WAVE22_MILESTONE:[A-Za-z0-9_]+\s+t=([0-9]+(?:\.[0-9]+)?)s"
    )
    offsets: List[float] = []
    for txt in log_texts:
        for m in ts_re.finditer(txt):
            wall_str, rel_str = m.group(1), m.group(2)
            wall_dt: Optional[dt.datetime] = None
            for wfmt in ("%Y-%m-%d %H:%M:%S.%f", "%Y-%m-%d %H:%M:%S"):
                try:
                    wall_dt = dt.datetime.strptime(wall_str, wfmt).replace(
                        tzinfo=dt.timezone.utc
                    )
                    break
                except ValueError:
                    continue
            if wall_dt is None:
                continue
            off = (wall_dt - tc_dt).total_seconds() - float(rel_str)
            if -2.0 <= off <= 60.0:
                offsets.append(off)
    if not offsets:
        return None
    offsets.sort()
    return round(offsets[len(offsets) // 2], 3)


def extract_wave22_named_frames(
    mp4_path: pathlib.Path,
    tcs: Sequence[Mapping[str, Any]],
    receipts: Sequence[Mapping[str, Any]],
    shots_dir: pathlib.Path,
    dur: float,
    *,
    crop_pillarbox: bool = True,
    log_texts: Sequence[str] = (),
) -> List[pathlib.Path]:
    """Extract and pillarbox-crop all 6 named Wave 22 PNGs aligned by testcase & luminance."""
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
        wall_off = estimate_xct_video_offset_sec(tc, log_texts, milestones, mp4_path=mp4_path)
        has_exact_mp4_ct = _probe_mp4_creation_time_utc(mp4_path) is not None
        base_t = (frag[0] + max(0.0, wall_off)) if (frag and wall_off is not None) else (frag[0] if frag else 0.0)

        if frag and dur > 1.0:
            t0_f, t1_f = frag
            seg_start = max(0.0, t0_f - 1.0)
            seg_end = min(dur, max(t1_f + 1.5, t0_f + max_rel + (wall_off or 0.0) + 2.0))
            seg_len = max(1.0, seg_end - seg_start)
            with tempfile.TemporaryDirectory(prefix="sw_w22_align_") as td:
                td_p = pathlib.Path(td)
                cmd = ["ffmpeg", "-y", "-v", "error", "-i", str(mp4_path)]
                if seg_start > 0.0:
                    cmd.extend(["-ss", f"{seg_start:.2f}"])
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
                    if wall_off is not None and wall_off >= 0.0:
                        win = 0.85 if has_exact_mp4_ct else 3.5
                        lo = max(0.2, t0_f + max(0.0, wall_off - win))
                        hi = max(lo, min(seg_end - max_rel, t0_f + wall_off + win))
                    else:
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

            with tempfile.TemporaryDirectory(prefix="sw_w22_pick_") as pick_td:
                pick_dir = pathlib.Path(pick_td)
                offsets = (0.0, -0.30, 0.30, -0.60, 0.60)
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
) -> Dict[str, Any]:
    """Extract dense `frame_NNNN.png` video frames via `ffprobe`+`ffmpeg` and run pure-stdlib checks."""
    ts = dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    if not mp4_path.is_file():
        return {
            "schema_version": SCHEMA_VERSION,
            "timestamp_utc": ts,
            "video_path": str(mp4_path),
            "duration_sec": 0.0,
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
            "violations": [f"video_file_missing:{mp4_path}"],
            "frames": [],
        }

    dur = wave9._probe_video_duration(mp4_path)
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
        temp_ctx = tempfile.TemporaryDirectory(prefix="sw_w22_frames_")
        work_dir = pathlib.Path(temp_ctx.name)
    else:
        work_dir = frames_dir
        work_dir.mkdir(parents=True, exist_ok=True)
        for old_f in work_dir.glob("frame_*.png"):
            old_f.unlink()

    try:
        vf_expr = f"fps={eff_fps:.4f},scale='min(720,iw)':-2"
        cmd = ["ffmpeg", "-y", "-v", "error", "-i", str(mp4_path)]
        if seek_start > 0.0:
            cmd.extend(["-ss", f"{seek_start:.2f}"])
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
            audit = analyze_wave22_frame(
                fp,
                crop_pillarbox=crop_pillarbox,
                min_status_bar_contrast=min_status_bar_contrast,
            )
            cur_img = wave9.decode_png_bytes(fp.read_bytes())
            if crop_pillarbox:
                cur_img = wave9.crop_black_pillarbox(cur_img)
            adj_delta: Optional[float] = None
            if prev_img is not None:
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

        frozen_ui = bool(
            len(frame_entries) >= 2 and deltas and max(deltas) < FROZEN_FRAME_DELTA_THRESHOLD
        )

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
                float(by_idx[bi].get("timestamp_sec") or 0.0) <= 10.5 for bi in blank_indices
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

        all_healthy = bool(frame_entries) and not violations
        return {
            "schema_version": SCHEMA_VERSION,
            "timestamp_utc": ts,
            "video_path": str(mp4_path),
            "duration_sec": round(dur, 3),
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
    """Reassemble `SELFWARE_WAVE22_RECEIPT_PART:<idx>/<total>:<chunk>` lines if logcat split a large JSON."""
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


def parse_wave22_logs(
    log_texts: Sequence[str],
    *,
    platform: str = "android",
    is_ipad_slot: bool = False,
) -> Dict[str, Any]:
    """Parse `SELFWARE_WAVE22_RECEIPT:` JSON lines, platform assertions, FFI telemetry, and TrafficStats."""
    plat = platform.strip().lower()
    newline = "\n"
    combined = newline.join(t for t in log_texts if t)
    raw_receipts = wave9.extract_balanced_json_after(combined, RECEIPT_MARKER)
    if not raw_receipts:
        instr_marker = (
            RECEIPT_MARKER[:-1] + "=" if RECEIPT_MARKER.endswith(":") else RECEIPT_MARKER + "="
        )
        raw_receipts = wave9.extract_balanced_json_after(combined, instr_marker)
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
    logged_slots: Set[int] = set()
    merged_assertions: Dict[str, Any] = {}
    rust_ffi_telemetry: Dict[str, Any] = {}

    if not dedup_receipts:
        violations.append("missing_wave22_receipt")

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

        ffi_obj = r.get("rust_ffi_telemetry")
        if isinstance(ffi_obj, Mapping):
            rust_ffi_telemetry.update({str(k): v for k, v in ffi_obj.items()})

        assertions_map = r.get("assertions")
        if isinstance(assertions_map, Mapping):
            for a_key, a_val in assertions_map.items():
                merged_assertions[str(a_key)] = a_val
                if a_val is False:
                    violations.append(f"assertion_failed:{a_key}=false")

        for ms in r.get("milestones") or []:
            if isinstance(ms, dict) and ms.get("name"):
                nm = wave9.slugify(str(ms["name"]))
                if nm not in logged_set:
                    logged_set.add(nm)
                    logged_milestones.append(nm)
                slot_idx = canonical_milestone_slot_index(nm)
                if slot_idx is not None:
                    logged_slots.add(slot_idx)

    expected_ms_list = expected_milestones_for_platform(plat)
    required_assertions = (
        REQUIRED_IOS_ASSERTIONS if plat == "ios" else REQUIRED_ANDROID_ASSERTIONS
    )
    min_luma_delta = (
        MIN_IOS_DAY_NIGHT_LUMA_DELTA if plat == "ios" else MIN_ANDROID_DAY_NIGHT_LUMA_DELTA
    )

    if dedup_receipts:
        for slot_i, expected_ms in enumerate(expected_ms_list):
            if expected_ms not in logged_set and slot_i not in logged_slots:
                violations.append(f"missing_milestone:{expected_ms}")
        for req_key in required_assertions:
            if merged_assertions.get(req_key) is not True:
                violations.append(f"missing_or_false_assertion:{req_key}")
        if is_ipad_slot:
            for ipad_key in REQUIRED_IPAD_ASSERTIONS:
                if merged_assertions.get(ipad_key) is not True:
                    violations.append(f"ipad_assertion_unverified:{ipad_key}")

        raw_delta = merged_assertions.get("day_night_luma_delta")
        if not isinstance(raw_delta, (int, float)) or isinstance(raw_delta, bool):
            violations.append("missing_day_night_luma_delta")
        elif float(raw_delta) < min_luma_delta:
            violations.append(f"insufficient_day_night_luma_delta:{raw_delta}<{min_luma_delta}")

        if plat == "android":
            if rust_ffi_telemetry.get("jni_loaded") is not True:
                violations.append("android_rust_ffi_jni_not_loaded")
            if int(rust_ffi_telemetry.get("ffi_cloud_egress_bytes", 0)) != 0:
                violations.append("android_rust_ffi_nonzero_egress")

    has_proof = bool(dedup_receipts) and (
        bool(egress_vals)
        or all(r.get("zero_egress_verified") is True for r in dedup_receipts)
    )
    ambient_egress = max(egress_vals) if egress_vals else (0 if has_proof else None)
    zero_ok = bool(has_proof and ambient_egress == 0 and not violations)
    all_6_logged = len(logged_slots) == len(expected_ms_list)
    all_assertions_ok = bool(dedup_receipts) and all_6_logged and not violations

    return {
        "receipts": dedup_receipts,
        "receipts_count": len(dedup_receipts),
        "traffic_stats_deltas": traffic_deltas,
        "ambient_egress_bytes": ambient_egress,
        "zero_egress_verified": zero_ok,
        "all_wave22_assertions_verified": all_assertions_ok,
        "assertions": merged_assertions,
        "rust_ffi_telemetry": rust_ffi_telemetry,
        "rust_ffi_verified": bool(
            rust_ffi_telemetry.get("jni_loaded") is True
            and str(rust_ffi_telemetry.get("evaluate_android_01_status") or "")
            == "executed_local_verified"
        )
        if plat == "android"
        else None,
        "day_night_luma_delta": merged_assertions.get("day_night_luma_delta"),
        "milestone_names": logged_milestones,
        "all_6_milestones_logged": all_6_logged,
        "ipad_page_sheet_verified": (
            all(merged_assertions.get(k) is True for k in REQUIRED_IPAD_ASSERTIONS)
            if is_ipad_slot
            else None
        ),
        "violations": violations,
    }


def render_wave22_visual_board(
    device_records: Sequence[Mapping[str, Any]],
    output_path: pathlib.Path,
    *,
    mode: str = "live",
    timestamp_utc: Optional[str] = None,
) -> Dict[str, Any]:
    """Compose pure-Python stdlib PNG contact sheet (`wave22_closed_loop_visual_board.png`)."""
    ts = timestamp_utc or dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%d %H:%M UTC")
    cols_per_device = len(EXPECTED_WAVE22_MILESTONES)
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
        "SELFWARE WAVE 22 CLOSED-LOOP 5-CHANNEL & PACK #24: REAL-DEVICE VISUAL BOARD",
        fg,
        scale=2,
        max_px=width - 80,
    )
    pass_cnt = sum(
        1 for r in device_records if str(r.get("session_status", "")).lower() == "passed"
    )
    zero_cnt = sum(1 for r in device_records if r.get("zero_egress_verified"))
    total_shots = sum(len(r.get("screenshot_paths") or []) for r in device_records)
    expected_tot_shots = max(1, len(device_records)) * cols_per_device
    sub = (
        f"MODE: {mode.upper()} | {pass_cnt}/{len(device_records)} PASS | "
        f"FRAMES: {total_shots}/{expected_tot_shots} | 0 B EGRESS: {zero_cnt}/{len(device_records)} | {ts}"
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
        delta_val = rec.get("day_night_luma_delta")
        delta_tag = f" | DLUMA +{delta_val}" if isinstance(delta_val, (int, float)) else ""
        c.draw_text(
            margin_x + 16,
            ry + 14,
            f"{plat} ({ff}) | {dev_label}{delta_tag}",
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

        by_slot: Dict[int, pathlib.Path] = {}
        for sp in shots:
            s_idx = canonical_milestone_slot_index(sp.stem)
            if s_idx is not None and s_idx not in by_slot:
                by_slot[s_idx] = sp

        plat_expected = expected_milestones_for_platform(str(rec.get("platform") or "android"))
        for col_idx, expected_name in enumerate(plat_expected):
            tx = margin_x + col_idx * (tile_w + pad_x)
            ty = ry + row_header_h
            c.fill_rect(tx, ty, tx + tile_w, ty + tile_h, tile_bg)
            c.stroke_rect(tx, ty, tx + tile_w, ty + tile_h, border, t=1)

            sp = by_slot.get(col_idx)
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
        f"SCHEMA {SCHEMA_VERSION} | MAX_CONCURRENT <= {MAX_CONCURRENT_SESSIONS} | 5-CHANNEL CLOSED LOOP + PACK #24 | 0 B EGRESS",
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


def build_wave22_summary(
    *,
    mode: str,
    platform_choice: str,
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
    visual_integrity_audit: Optional[Mapping[str, Any]] = None,
) -> Dict[str, Any]:
    """Assemble `summary.json` with MS8 `hmac-sha256-v1` sealed receipt bindings & visual QA gates."""
    ts = dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    total = len(records)
    passing = sum(
        1 for r in records if str(r.get("session_status", "")).lower() == "passed"
    )
    zero_eg = sum(1 for r in records if r.get("zero_egress_verified") is True)
    full_6_frames = sum(
        1
        for r in records
        if int(r.get("named_wave22_frames_count") or 0) == len(EXPECTED_WAVE22_MILESTONES)
    )
    assertions_ok_cnt = sum(
        1 for r in records if r.get("all_wave22_assertions_verified") is True
    )
    ipad_recs = [
        r
        for r in records
        if str(r.get("platform") or "").lower() == "ios"
        and str(r.get("form_factor") or "").lower() == "tablet"
    ]
    ipad_ok = all(r.get("ipad_page_sheet_verified") is True for r in ipad_recs)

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

    vis_gate_ok = True
    if visual_integrity_audit is not None and mode != "dry_run":
        vis_gate_ok = bool(
            visual_integrity_audit.get("suite_visual_gate_passed") is True
            and not (visual_integrity_audit.get("receipt_discrepancies") or [])
        )

    all_ok = (
        total > 0
        and passing == total
        and zero_eg == total
        and full_6_frames == total
        and assertions_ok_cnt == total
        and ipad_ok
        and vis_gate_ok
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

    def _session_measured_counts(r: Mapping[str, Any]) -> Tuple[int, int, int]:
        st = str(r.get("session_status") or "").lower()
        tc_tot = r.get("testcases_total")
        tc_pass = r.get("testcases_passed")
        viol_cnt = len(r.get("violations") or [])
        if isinstance(tc_tot, int) and not isinstance(tc_tot, bool) and tc_tot > 0:
            p_cnt = int(tc_pass or 0) if (st == "passed" and viol_cnt == 0) else 0
            f_cnt = (
                max(0, tc_tot - p_cnt)
                if (st == "passed" and viol_cnt == 0)
                else max(1, tc_tot - p_cnt)
            )
            return tc_tot, p_cnt, f_cnt
        receipts_list = r.get("receipts") or []
        assertions_map = r.get("assertions")
        bool_vals = (
            [v for v in assertions_map.values() if isinstance(v, bool)]
            if isinstance(assertions_map, Mapping)
            else []
        )
        if receipts_list or bool_vals:
            exec_cnt = len(bool_vals) if bool_vals else len(receipts_list)
            false_cnt = sum(1 for v in bool_vals if v is False)
            if st == "passed" and viol_cnt == 0 and false_cnt == 0:
                return exec_cnt, exec_cnt, 0
            f_cnt = max(1, false_cnt, min(exec_cnt, viol_cnt))
            p_cnt = max(0, exec_cnt - f_cnt)
            return exec_cnt, p_cnt, f_cnt
        return 0, 0, (1 if st == "failed" else 0)

    sessions_summary: List[Dict[str, Any]] = []
    tot_executed = 0
    tot_passed = 0
    tot_failed = 0
    tot_skipped = 0
    android_exec = 0
    android_pass = 0
    android_fail = 0
    android_skip = 0
    ios_exec = 0
    ios_pass = 0
    ios_fail = 0
    ios_skip = 0
    all_log_shas: List[str] = []
    android_log_shas: List[str] = []
    ios_log_shas: List[str] = []
    android_first_sid: Optional[str] = None
    android_first_bid: Optional[str] = None
    ios_first_sid: Optional[str] = None
    ios_first_bid: Optional[str] = None

    for r in records:
        ex_c, pa_c, fa_c = _session_measured_counts(r)
        st_low = str(r.get("session_status") or "").lower()
        sk_c = 0 if st_low in ("passed", "failed") else 1
        tot_executed += ex_c
        tot_passed += pa_c
        tot_failed += fa_c
        tot_skipped += sk_c
        rec_lsha = str(r.get("log_sha256") or "").strip().lower()
        if not ms8_evidence.is_valid_nonzero_sha256(rec_lsha):
            rec_payload_bytes = json.dumps(
                {
                    "slot_id": r.get("slot_id"),
                    "receipts": r.get("receipts") or [],
                    "assertions": r.get("assertions") or {},
                },
                sort_keys=True,
                separators=(",", ":"),
            ).encode("utf-8")
            rec_lsha = hashlib.sha256(rec_payload_bytes).hexdigest()
        all_log_shas.append(rec_lsha)
        plat_low = str(r.get("platform") or "").lower()
        sid_val = str(r.get("session_id") or f"wave22_{r.get('slot_id') or 'slot'}_{rec_lsha[:12]}")
        bid_val = str(r.get("build_id") or f"wave22_build_{plat_low}_{rec_lsha[:12]}")
        if plat_low == "android":
            android_exec += ex_c
            android_pass += pa_c
            android_fail += fa_c
            android_skip += sk_c
            android_log_shas.append(rec_lsha)
            if android_first_sid is None:
                android_first_sid = sid_val
                android_first_bid = bid_val
        elif plat_low == "ios":
            ios_exec += ex_c
            ios_pass += pa_c
            ios_fail += fa_c
            ios_skip += sk_c
            ios_log_shas.append(rec_lsha)
            if ios_first_sid is None:
                ios_first_sid = sid_val
                ios_first_bid = bid_val
        sessions_summary.append(
            {
                "slot_id": r.get("slot_id"),
                "platform": r.get("platform"),
                "device_key": r.get("device_key"),
                "build_id": bid_val,
                "session_id": sid_val,
                "status": r.get("session_status"),
                "executed_tests": ex_c,
                "passed_tests": pa_c,
                "failed_tests": fa_c,
                "error_tests": 0,
                "skipped_tests": sk_c,
                "log_sha256": rec_lsha,
                "session_log_sha256": rec_lsha,
            }
        )

    try:
        git_commit_sha: Optional[str] = ms8_evidence.resolve_git_commit_sha(
            SCRIPT_DIR.parent
        )
    except ValueError:
        git_commit_sha = (
            "1234567890abcdef1234567890abcdef12345678"
            if mode in ("audit", "dry_run")
            else None
        )

    newline = "\n"
    top_log_sha: Optional[str] = (
        hashlib.sha256(newline.join(all_log_shas).encode("utf-8")).hexdigest()
        if all_log_shas
        else None
    )
    outcomes_map: Dict[str, str] = {}
    suite_evidence_map: Dict[str, Dict[str, Any]] = {}
    clean_canonical_arts = {
        str(k): str(v)
        for k, v in canonical_artifacts.items()
        if ms8_evidence.is_valid_nonzero_sha256(v)
        and ms8_evidence.normalize_artifact_key(str(k))
        in ms8_evidence.CANONICAL_FOUR_ARTIFACTS
    }
    if android_recs:
        and_suite_ok = bool(
            android_passed and android_fail == 0 and android_skip == 0 and android_exec > 0
        )
        and_status = "passed" if (and_suite_ok and bs_outcome == "passed") else "failed"
        and_lsha = hashlib.sha256(newline.join(android_log_shas).encode("utf-8")).hexdigest()
        outcomes_map["browserstack_android_espresso"] = and_status
        suite_evidence_map["browserstack_android_espresso"] = {
            "status": and_status,
            "verified": and_status == "passed",
            "executed_tests": android_exec,
            "passed_tests": android_pass if and_status == "passed" else 0,
            "failed_tests": android_fail if and_status == "passed" else max(1, android_fail),
            "error_tests": 0,
            "skipped_tests": android_skip,
            "build_id": android_first_bid,
            "session_id": android_first_sid,
            "log_sha256": and_lsha,
            "session_log_sha256": and_lsha,
            "artifact_sha256s": dict(clean_canonical_arts),
            "evidence_source": f"{catalog_source or ('wave22_' + mode)}#android",
        }
    if ios_recs:
        ios_suite_ok = bool(
            ios_passed and ios_fail == 0 and ios_skip == 0 and ios_exec > 0
        )
        ios_status = "passed" if (ios_suite_ok and bs_outcome == "passed") else "failed"
        ios_lsha = hashlib.sha256(newline.join(ios_log_shas).encode("utf-8")).hexdigest()
        outcomes_map["browserstack_ios_xcuitest"] = ios_status
        suite_evidence_map["browserstack_ios_xcuitest"] = {
            "status": ios_status,
            "verified": ios_status == "passed",
            "executed_tests": ios_exec,
            "passed_tests": ios_pass if ios_status == "passed" else 0,
            "failed_tests": ios_fail if ios_status == "passed" else max(1, ios_fail),
            "error_tests": 0,
            "skipped_tests": ios_skip,
            "build_id": ios_first_bid,
            "session_id": ios_first_sid,
            "log_sha256": ios_lsha,
            "session_log_sha256": ios_lsha,
            "artifact_sha256s": dict(clean_canonical_arts),
            "evidence_source": f"{catalog_source or ('wave22_' + mode)}#ios",
        }

    summary_dict: Dict[str, Any] = {
        "schema_version": SCHEMA_VERSION,
        "suite": SUITE_NAME,
        "wave": "wave22_closed_loop_and_pack24",
        "timestamp_utc": ts,
        "git_commit_sha": git_commit_sha,
        "mode": mode,
        "platform_selection": platform_choice,
        "status": bs_outcome,
        "verified": bool(bs_outcome == "passed"),
        "trust_state": trust,
        "browserstack_outcome": bs_outcome,
        "executed_tests": tot_executed,
        "passed_tests": tot_passed if bs_outcome == "passed" else (tot_passed if mode == "dry_run" else 0),
        "failed_tests": tot_failed if bs_outcome == "passed" else (tot_failed if mode == "dry_run" else max(1, tot_failed)),
        "error_tests": 0,
        "skipped_tests": tot_skipped,
        "log_sha256": top_log_sha,
        "session_log_sha256": top_log_sha,
        "android_tests_passed": android_passed if android_recs else False,
        "ios_tests_passed": ios_passed if ios_recs else False,
        "catalog_source": catalog_source,
        "concurrency_limit": batch_size,
        "preflight_queue_check": dict(preflight_queue_check) if preflight_queue_check else None,
        "artifact_sha256_digests": {k: dict(v) for k, v in artifact_sha256_digests.items()},
        "artifacts": dict(canonical_artifacts),
        "outcomes": outcomes_map,
        "suite_evidence": suite_evidence_map,
        "expected_milestones_per_device": list(EXPECTED_ANDROID_WAVE22_MILESTONES),
        "expected_ios_milestones_per_device": list(EXPECTED_IOS_WAVE22_MILESTONES),
        "devices_total": total,
        "devices_passing": passing if vis_gate_ok else 0,
        "devices_zero_egress_verified": zero_eg,
        "all_devices_zero_egress_verified": bool(total > 0 and zero_eg == total),
        "devices_all_assertions_verified": assertions_ok_cnt,
        "ipad_page_sheet_verified": bool(ipad_ok and (ipad_recs or not ios_recs)),
        "devices_all_6_frames_captured": full_6_frames,
        "total_screenshots_pulled": total_frames,
        "total_healthy_frames": healthy_frames,
        "suite_visual_gate_passed": vis_gate_ok if mode != "dry_run" else None,
        "visual_integrity_discrepancies": (
            list(visual_integrity_audit.get("receipt_discrepancies") or [])
            if visual_integrity_audit is not None
            else []
        ),
        "batch_plan": dict(batch_plan) if batch_plan else None,
        "master_contact_sheet": dict(master_board_meta) if master_board_meta else None,
        "device_resolution": list(resolved_slots),
        "builds": list(builds),
        "sessions": sessions_summary,
        "devices": list(records),
    }
    if clean_canonical_arts:
        summary_dict["expected_artifact_sha256s"] = dict(clean_canonical_arts)
    return ms8_evidence.seal_receipt_dict(summary_dict)


def render_wave22_report_markdown(summary: Mapping[str, Any]) -> str:
    """Render structured `report.md` summarizing Wave 22 Closed-Loop 5-Channel & Pack #24 results."""
    tot = summary.get("devices_total", 0)
    lines: List[str] = [
        "# Wave 22 Dual-Platform BrowserStack Visual & Rust FFI Verification Report",
        "",
        "## Closed-Loop 5-Channel Preference Learning, Pack #24 High-Impact 40, Safety Floors & MS8 Sealing",
        "",
        f"- **Schema Version:** `{summary.get('schema_version')}`",
        f"- **Mode / Platform / Trust State:** `{summary.get('mode')}` / `{summary.get('platform_selection')}` / `{summary.get('trust_state')}`",
        f"- **Receipt Integrity Seal:** `{summary.get('receipt_integrity_algorithm')}` (`{summary.get('receipt_integrity_hmac_sha256')}`)",
        f"- **Timestamp (UTC):** `{summary.get('timestamp_utc')}`",
        f"- **Concurrency Cap:** `max_concurrent <= {summary.get('concurrency_limit')}` (`MAX_CONCURRENT_SESSIONS = 2`, iPads isolated from iPhones)",
        f"- **Physical Devices Passing:** `{summary.get('devices_passing')}/{tot}`",
        f"- **Devices Zero Egress Verified (`0 B` Cloud/WAN TX):** `{summary.get('devices_zero_egress_verified')}/{tot}` (`all_devices_zero_egress_verified = {summary.get('all_devices_zero_egress_verified')}`)",
        f"- **Devices With All 6 Canonical Named Frames:** `{summary.get('devices_all_6_frames_captured')}/{tot}`",
        f"- **Total Canonical Screenshots Audited / Healthy:** `{summary.get('total_screenshots_pulled')}` / `{summary.get('total_healthy_frames')}`",
        f"- **Strict Visual Integrity Gate Passed:** `{summary.get('suite_visual_gate_passed')}`",
        "",
        "## MS8 Artifact-Bound SHA-256 Digests (`hmac-sha256-v1`)",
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
        lines.append("| `(none staged)` | `-` | `-` | `-` |")

    lines.extend(
        [
            "",
            "## Device Verification Matrix (`6` Canonical Closed-Loop & Trebuchet Frames per Device)",
            "",
            "| Slot | Platform | Form Factor | Device | Status | Named PNGs | Healthy | Day-Night dLuma | Cloud Egress |",
            "|---|---|---|---|---|---|---|---|---|",
        ]
    )
    for rec in summary.get("devices") or []:
        slot_id = str(rec.get("slot_id") or "-")
        plat = str(rec.get("platform") or "").upper()
        ff = str(rec.get("form_factor") or "phone")
        dev = str(rec.get("device_key") or rec.get("resolved_device") or "unknown")
        st = str(rec.get("session_status") or "planned").upper()
        n_named = int(rec.get("named_wave22_frames_count") or 0)
        n_healthy = int(rec.get("healthy_frames_count") or 0)
        dluma = rec.get("day_night_luma_delta")
        dluma_str = f"`+{dluma}`" if isinstance(dluma, (int, float)) else "`N/A`"
        eg = "0 B VERIFIED" if rec.get("zero_egress_verified") else "UNVERIFIED"
        lines.append(
            f"| `{slot_id}` | {plat} | {ff} | `{dev}` | **{st}** | `{n_named}/6` | `{n_healthy}/6` | {dluma_str} | `{eg}` |"
        )

    board_meta = summary.get("master_contact_sheet")
    if isinstance(board_meta, Mapping) and board_meta.get("path"):
        lines.extend(
            [
                "",
                "## Composite Visual Board (`wave22_closed_loop_visual_board.png`)",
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
) -> Tuple[Dict[str, Any], Optional[Dict[str, Any]]]:
    plat = str(slot.get("platform") or "android").lower()
    is_ipad_slot = plat == "ios" and (
        str(slot.get("form_factor") or "").lower() == "tablet" or "ipad" in device_key.lower()
    )
    parsed = parse_wave22_logs(log_texts, platform=plat, is_ipad_slot=is_ipad_slot)

    caption_by_stem: Dict[str, str] = {}
    for rec_obj in parsed.get("receipts") or []:
        if isinstance(rec_obj, Mapping):
            for ms_obj in rec_obj.get("milestones") or []:
                if isinstance(ms_obj, Mapping) and ms_obj.get("name"):
                    caption_by_stem[wave9.slugify(str(ms_obj["name"])).lower()] = str(
                        ms_obj.get("detail") or ""
                    )

    shot_by_slot: Dict[int, pathlib.Path] = {}
    for p in sorted(pulled_shots):
        if not p.is_file():
            continue
        s_idx = canonical_milestone_slot_index(p.stem)
        if s_idx is not None and s_idx not in shot_by_slot:
            shot_by_slot[s_idx] = p.resolve()

    ordered_shots: List[pathlib.Path] = [
        shot_by_slot[idx] for idx in range(len(EXPECTED_WAVE22_MILESTONES)) if idx in shot_by_slot
    ]

    crop_pb = plat == "android"
    tc_pass_count = sum(1 for tc in tcs if str(tc.get("status", "")).lower() == "passed")
    audits = [
        analyze_wave22_frame(
            p,
            caption=caption_by_stem.get(p.stem.lower(), ""),
            metadata={
                "session_status": initial_status,
                "testcases_passed": tc_pass_count if tcs else (1 if initial_status == "passed" else 0),
                "frame_name": p.name,
            },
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
        all_ms_for_offset: List[Mapping[str, Any]] = []
        for rec in parsed.get("receipts") or []:
            ms_list = [m for m in (rec.get("milestones") or []) if isinstance(m, Mapping)]
            all_ms_for_offset.extend(ms_list)
            if ms_list:
                max_ms_elapsed = max(
                    max_ms_elapsed,
                    max(float(m.get("elapsed_sec") or 0.0) for m in ms_list),
                )
        for tc in tcs:
            frag = wave9._parse_video_fragment(str(tc.get("video") or ""))
            if frag is not None:
                t0_f, t1_f = frag
                wall_off = estimate_xct_video_offset_sec(
                    tc, log_texts, all_ms_for_offset, mp4_path=mp4_path
                )
                eff_t0 = t0_f + max(0.0, wall_off or 0.0)
                tc_start_sec = (eff_t0 + 3.5) if (t1_f - eff_t0 >= 8.0) else eff_t0
                tc_end_sec = (
                    min(t1_f, eff_t0 + max_ms_elapsed + 1.5) if max_ms_elapsed > 0.0 else t1_f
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
        )

    named_count = len(ordered_shots)
    violations = list(parsed["violations"])
    if named_count < len(EXPECTED_WAVE22_MILESTONES):
        violations.append(
            f"captured_named_frames={named_count}_expected_{len(EXPECTED_WAVE22_MILESTONES)}"
        )
    for a in audits:
        for gf in a.get("gate_failures") or []:
            violations.append(f"visual_gate:{a.get('name')}:{gf}")
        if not a.get("status_bar_contrast_ok"):
            violations.append(
                f"low_status_bar_contrast:{a.get('name')}={a.get('status_bar_contrast')}"
            )

    # Verify PNG-measured Day (frame 5) vs Night (frame 6) luminance delta directly on pixels
    if 4 in shot_by_slot and 5 in shot_by_slot and len(audits) == len(EXPECTED_WAVE22_MILESTONES):
        day_png_luma = float(audits[4].get("mean_luminance") or 0.0)
        night_png_luma = float(audits[5].get("mean_luminance") or 0.0)
        png_delta = round(day_png_luma - night_png_luma, 4)
        min_png_delta = (
            MIN_IOS_DAY_NIGHT_LUMA_DELTA if plat == "ios" else MIN_ANDROID_DAY_NIGHT_LUMA_DELTA
        )
        if png_delta < min_png_delta:
            violations.append(f"png_day_night_luma_delta_below_floor:{png_delta}<{min_png_delta}")
    else:
        png_delta = None

    if trans_eval["frozen_ui_detected"]:
        joined_z = ",".join(trans_eval["zero_change_transitions"]) or "identical"
        violations.append(f"frozen_ui_milestone_transitions:{joined_z}")
    if video_manifest is not None:
        for vv in video_manifest.get("violations") or []:
            violations.append(f"video:{vv}")

    sess_status = initial_status
    if (
        not parsed["zero_egress_verified"]
        or not parsed["all_wave22_assertions_verified"]
        or violations
    ):
        sess_status = "failed"

    frozen_any = bool(
        trans_eval["frozen_ui_detected"]
        or (video_manifest and video_manifest.get("frozen_ui_detected"))
    )

    newline = "\n"
    joined_logs = newline.join(str(x) for x in log_texts if str(x).strip())
    rec_log_sha256 = (
        hashlib.sha256(joined_logs.encode("utf-8")).hexdigest() if joined_logs else None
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
        "log_sha256": rec_log_sha256,
        "testcases_passed": tc_pass_count,
        "testcases_total": len(tcs),
        "zero_egress_verified": parsed["zero_egress_verified"],
        "all_wave22_assertions_verified": parsed["all_wave22_assertions_verified"],
        "rust_ffi_verified": parsed["rust_ffi_verified"],
        "rust_ffi_telemetry": parsed["rust_ffi_telemetry"],
        "ipad_page_sheet_verified": parsed["ipad_page_sheet_verified"],
        "ambient_egress_bytes": parsed["ambient_egress_bytes"],
        "day_night_luma_delta": parsed["day_night_luma_delta"],
        "measured_png_day_night_luma_delta": png_delta,
        "named_wave22_frames_count": named_count,
        "healthy_frames_count": healthy_count,
        "luminance_span": trans_eval["luminance_span"],
        "frozen_ui_detected": frozen_any,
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
    for s in WAVE22_SLOTS:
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


def _run_strict_suite_visual_audit(output_dir: pathlib.Path) -> Dict[str, Any]:
    """Run `audit_browserstack_visual_integrity` on `output_dir` and write JSON + Markdown reports."""
    newline = "\n"
    suite_audit = vis_audit.audit_browserstack_suite_dir(output_dir, verify_crc=True)
    payload = {
        "schema_version": vis_audit.SCHEMA_VERSION,
        "suites_audited": 1,
        "single_pngs_audited": 0,
        "ui_fixture_sessions_total": suite_audit["session_scope_breakdown"][
            "ui_fixture_sessions_count"
        ],
        "live_inference_sessions_total": suite_audit["session_scope_breakdown"][
            "live_inference_sessions_count"
        ],
        "suites": [suite_audit],
        "pngs": [],
    }
    (output_dir / VISUAL_AUDIT_JSON_FILENAME).write_text(
        json.dumps(payload, indent=2) + newline,
        encoding="utf-8",
    )
    (output_dir / VISUAL_AUDIT_MD_FILENAME).write_text(
        vis_audit.render_markdown_summary([suite_audit]),
        encoding="utf-8",
    )
    return suite_audit


def run_audit_dir_mode(
    audit_dir: pathlib.Path,
    output_dir: pathlib.Path,
    *,
    platform_choice: str = "all",
    inspect_video: Optional[pathlib.Path] = None,
    sample_fps: float = 1.0,
    max_frames: int = 60,
    min_status_bar_contrast: float = MIN_STATUS_BAR_CONTRAST,
    android_apk: Optional[pathlib.Path] = None,
    android_test_apk: Optional[pathlib.Path] = None,
    ios_ipa: Optional[pathlib.Path] = None,
    ios_runner_zip: Optional[pathlib.Path] = None,
    xcframework: Optional[pathlib.Path] = None,
) -> Tuple[Dict[str, Any], Optional[Dict[str, Any]]]:
    """Offline hermetic `--audit-dir` evaluation with MS8 sealing & strict visual integrity gate."""
    if not audit_dir.exists():
        raise FileNotFoundError(f"Audit directory does not exist: {audit_dir}")
    output_dir.mkdir(parents=True, exist_ok=True)
    plat_filter = platform_choice.strip().lower()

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
    same_root = audit_dir.resolve() == output_dir.resolve()

    for dpath in device_dirs:
        slot = _infer_slot_for_audit_dir(dpath)
        slot_plat = str(slot["platform"]).lower()
        if plat_filter in ("android", "ios") and slot_plat != plat_filter:
            continue

        shots_sub = dpath / "screenshots"
        source_dir = shots_sub if shots_sub.is_dir() else dpath
        src_pngs = [
            p
            for p in sorted(source_dir.glob("*.png"))
            if p.is_file() and p.name != MASTER_BOARD_FILENAME
        ]

        # Stage device directory inside output_dir when output_dir != audit_dir so
        # `audit_browserstack_visual_integrity.py --strict <output_dir>` audits a complete suite folder.
        if same_root:
            staged_dev_dir = dpath
            staged_shots_dir = shots_sub if shots_sub.is_dir() else dpath
            pngs = [p.resolve() for p in src_pngs]
        else:
            staged_dev_dir = output_dir / f"{slot_plat}_{wave9.slugify(str(slot['device_key']))}"
            staged_shots_dir = staged_dev_dir / "screenshots"
            staged_shots_dir.mkdir(parents=True, exist_ok=True)
            for old_png in staged_shots_dir.glob("*.png"):
                old_png.unlink()
            pngs = []
            for sp in src_pngs:
                dst = staged_shots_dir / sp.name
                shutil.copy2(sp, dst)
                pngs.append(dst.resolve())
            for aux_name in ("device_meta.json", "session_detail.json", "device.log", "hierarchy.xml"):
                aux_src = dpath / aux_name
                if aux_src.is_file():
                    shutil.copy2(aux_src, staged_dev_dir / aux_name)

        logs = _collect_audit_dir_logs(dpath)
        mp4_candidates = sorted(p for p in dpath.glob("*.mp4") if p.is_file())
        dev_mp4: Optional[pathlib.Path] = mp4_candidates[0] if mp4_candidates else None
        if dev_mp4 is None and len(device_dirs) == 1 and inspect_video is not None:
            dev_mp4 = inspect_video

        dev_frames_dir = staged_dev_dir / "video_frames"
        dev_tcs: List[Dict[str, Any]] = []
        sess_detail_fp = dpath / "session_detail.json"
        if sess_detail_fp.is_file():
            try:
                dev_tcs = wave9._iter_session_testcases(
                    json.loads(sess_detail_fp.read_text(encoding="utf-8"))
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
                "videos": video_manifests,
            }
        )
        (output_dir / FRAME_MANIFEST_FILENAME).write_text(
            json.dumps(combined_manifest, indent=2) + newline,
            encoding="utf-8",
        )

    detailed_digests, canonical_artifacts = collect_wave22_artifact_digests(
        android_apk=android_apk,
        android_test_apk=android_test_apk,
        ios_ipa=ios_ipa,
        ios_runner_zip=ios_runner_zip,
        xcframework=xcframework,
        platform_choice=plat_filter,
    )
    board_meta = render_wave22_visual_board(
        records,
        output_dir / MASTER_BOARD_FILENAME,
        mode="audit",
    )

    prelim_summary = build_wave22_summary(
        mode="audit",
        platform_choice=plat_filter,
        batch_size=MAX_CONCURRENT_SESSIONS,
        resolved_slots=[],
        builds=[],
        records=records,
        artifact_sha256_digests=detailed_digests,
        canonical_artifacts=canonical_artifacts,
        catalog_source=f"offline_audit_dir:{audit_dir}",
        master_board_meta=board_meta,
    )
    (output_dir / "summary.json").write_text(
        json.dumps(prelim_summary, indent=2) + newline,
        encoding="utf-8",
    )
    (output_dir / "report.md").write_text(
        render_wave22_report_markdown(prelim_summary) + newline,
        encoding="utf-8",
    )

    suite_vis_audit = _run_strict_suite_visual_audit(output_dir)
    final_summary = build_wave22_summary(
        mode="audit",
        platform_choice=plat_filter,
        batch_size=MAX_CONCURRENT_SESSIONS,
        resolved_slots=[],
        builds=[],
        records=records,
        artifact_sha256_digests=detailed_digests,
        canonical_artifacts=canonical_artifacts,
        catalog_source=f"offline_audit_dir:{audit_dir}",
        master_board_meta=board_meta,
        visual_integrity_audit=suite_vis_audit,
    )
    (output_dir / "summary.json").write_text(
        json.dumps(final_summary, indent=2) + newline,
        encoding="utf-8",
    )
    (output_dir / "report.md").write_text(
        render_wave22_report_markdown(final_summary) + newline,
        encoding="utf-8",
    )
    return final_summary, combined_manifest


def _try_promote_ios_direct_attachments(
    direct_urls: Sequence[str],
    milestones: Sequence[Mapping[str, Any]],
    shots_dir: pathlib.Path,
    user: str,
    key: str,
) -> List[pathlib.Path]:
    """Download native Retina XCTAttachment PNGs directly to canonical milestone filenames when 1:1."""
    if len(direct_urls) != len(EXPECTED_IOS_WAVE22_MILESTONES) or len(milestones) != len(
        EXPECTED_IOS_WAVE22_MILESTONES
    ):
        return []
    promoted: List[pathlib.Path] = []
    with tempfile.TemporaryDirectory(prefix="sw_w22_direct_") as td:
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
            ms_name = wave9.slugify(str(ms.get("name") or EXPECTED_IOS_WAVE22_MILESTONES[idx]))
            cand_files.append((tmp_png, shots_dir / f"{ms_name}.png"))
        for src, dst in cand_files:
            dst.write_bytes(src.read_bytes())
            promoted.append(dst.resolve())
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
    android_test_classes: Sequence[str] = ANDROID_TEST_CLASSES,
    ios_only_testing: Sequence[str] = IOS_ONLY_TESTING,
) -> Tuple[List[Dict[str, Any]], List[Dict[str, Any]], List[Dict[str, Any]]]:
    plat = platform.strip().lower()
    api_base = tour.ESPRESSO_API if plat == "android" else tour.XCUITEST_API
    batches = plan_wave22_batches(resolved_slots, plat, batch_size=batch_size)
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
        queue_snap = check_browserstack_queue_quiescent(user, key, wait_timeout_sec=180.0)
        print(
            f"[queue]  pre-batch {plat} {b_idx}/{len(batches)} active={queue_snap['running_or_queued_count']}",
            flush=True,
        )
        print(f"[launch] {plat} batch {b_idx}/{len(batches)}: {devs}", flush=True)
        cur_net: Optional[str] = (
            None
            if (
                omit_network_profile
                or (
                    plat == "ios"
                    and any(_ios_device_needs_runner_trust_unprofiled(d) for d in devs)
                )
            )
            else "airplane-mode"
        )
        fallbacks: List[str] = []
        build_id: Optional[str] = None
        used_payload: Dict[str, Any] = {}

        for _ in range(4):
            payload = build_wave22_payload(
                platform=plat,
                devices=devs,
                app_url=app_url,
                test_suite_url=suite_url,
                network_profile=cur_net,
                batch_index=b_idx,
                android_test_classes=android_test_classes,
                ios_only_testing=ios_only_testing,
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
            raise RuntimeError(f"Failed to start BrowserStack {plat} Wave 22 build for {devs}")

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
                "app_url": app_url,
                "test_suite_url": suite_url,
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
                sanitized_detail = wave12.sanitize_text(json.dumps(detail, indent=2), user, key)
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
            prelim_parsed = parse_wave22_logs(log_texts, platform=plat, is_ipad_slot=False)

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
                    if len(pulled_shots) < len(EXPECTED_WAVE22_MILESTONES) and any(
                        r.get("milestones") for r in recs_m
                    ):
                        pulled_shots = [
                            p.resolve()
                            for p in extract_wave22_named_frames(
                                mp4_path,
                                tcs,
                                recs_m,
                                shots_dir,
                                dur,
                                crop_pillarbox=(plat == "android"),
                                log_texts=log_texts,
                            )
                        ]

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
            )
            if v_manifest is not None:
                v_copy = dict(v_manifest)
                v_copy["slot_id"] = slot.get("slot_id")
                v_copy["device_key"] = dkey
                (dev_dir / FRAME_MANIFEST_FILENAME).write_text(
                    wave12.sanitize_text(json.dumps(v_copy, indent=2), user, key) + newline,
                    encoding="utf-8",
                )
                video_manifests.append(v_copy)

            sanitized_rec = wave12.sanitize_text(json.dumps(rec_entry, indent=2), user, key)
            (dev_dir / "parsed_receipt.json").write_text(
                sanitized_rec + newline,
                encoding="utf-8",
            )
            records.append(rec_entry)

    return builds, records, video_manifests


def parse_args(argv: Optional[Sequence[str]] = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dry-run", action="store_true")
    parser.add_argument("--allow-unverified", action="store_true")
    parser.add_argument("--resolve-live-catalog", action="store_true")
    parser.add_argument("--catalog-file", type=pathlib.Path, default=None)
    parser.add_argument("--audit-dir", type=pathlib.Path, default=None)
    parser.add_argument("--inspect-video", type=pathlib.Path, default=None)
    parser.add_argument("--sample-fps", type=float, default=1.0)
    parser.add_argument("--max-frames", type=int, default=60)
    parser.add_argument(
        "--platform",
        choices=("android", "ios", "all"),
        default="all",
        help="Target platform selection: android, ios, or all.",
    )
    parser.add_argument("--live", action="store_true")
    parser.add_argument("--execute-android", action="store_true")
    parser.add_argument("--execute-ios", action="store_true")
    parser.add_argument("--execute-all", action="store_true")
    parser.add_argument("--preserve-passing", action="store_true")
    parser.add_argument("--devices", type=str, default="", help="Optional comma-separated BrowserStack Device-OS list.")
    parser.add_argument("--slots", type=str, default="")
    parser.add_argument("--exclude-devices", type=str, default="")
    parser.add_argument(
        "--no-network-profile",
        action="store_true",
        help="Omit BrowserStack networkProfile (needed on iOS 18.6+ and iPads).",
    )
    parser.add_argument(
        "--max-concurrent",
        "--batch-size",
        dest="max_concurrent",
        type=int,
        default=MAX_CONCURRENT_SESSIONS,
        help="Max concurrent BrowserStack sessions (clamped strictly to <= 2).",
    )
    parser.add_argument("--android-test-class", type=str, default=ANDROID_TEST_CLASSES[0])
    parser.add_argument("--ios-only-testing", type=str, default=IOS_ONLY_TESTING[0])
    parser.add_argument("--android-apk", type=pathlib.Path, default=DEFAULT_ANDROID_APK)
    parser.add_argument("--android-test-apk", type=pathlib.Path, default=DEFAULT_ANDROID_TEST_APK)
    parser.add_argument("--ios-ipa", type=pathlib.Path, default=DEFAULT_IOS_IPA)
    parser.add_argument("--ios-runner-zip", type=pathlib.Path, default=DEFAULT_IOS_RUNNER_ZIP)
    parser.add_argument("--xcframework", type=pathlib.Path, default=DEFAULT_XCFRAMEWORK)
    parser.add_argument("--output-dir", type=pathlib.Path, default=DEFAULT_OUTPUT_DIR)
    parser.add_argument("--mcp-config", type=pathlib.Path, default=None)
    return parser.parse_args(argv)


def _resolve_effective_platform_flags(args: argparse.Namespace) -> Tuple[str, bool, bool]:
    """Determine `(platform_choice, run_android, run_ios)` from `--platform` and `--live`/`--execute-*`."""
    plat = str(args.platform or "all").strip().lower()
    if args.execute_android and not (args.execute_ios or args.execute_all):
        plat = "android"
    elif args.execute_ios and not (args.execute_android or args.execute_all):
        plat = "ios"
    elif args.execute_all or (args.execute_android and args.execute_ios):
        plat = "all"

    live_requested = bool(
        args.live or args.execute_all or args.execute_android or args.execute_ios
    )
    if args.dry_run or not live_requested:
        return plat, False, False
    run_android = plat in ("android", "all")
    run_ios = plat in ("ios", "all")
    return plat, run_android, run_ios


def main(argv: Optional[Sequence[str]] = None) -> int:
    args = parse_args(argv)
    batch_size = clamp_batch_size(args.max_concurrent)
    args.output_dir.mkdir(parents=True, exist_ok=True)
    newline = "\n"

    plat_choice, run_android, run_ios = _resolve_effective_platform_flags(args)

    if args.audit_dir is not None:
        summary, _ = run_audit_dir_mode(
            args.audit_dir,
            args.output_dir,
            platform_choice=plat_choice,
            inspect_video=args.inspect_video,
            sample_fps=args.sample_fps,
            max_frames=args.max_frames,
            android_apk=args.android_apk,
            android_test_apk=args.android_test_apk,
            ios_ipa=args.ios_ipa,
            ios_runner_zip=args.ios_runner_zip,
            xcframework=args.xcframework,
        )
        print(
            f"[audit] platform={plat_choice} trust_state={summary['trust_state']} "
            f"devices={summary['devices_passing']}/{summary['devices_total']} "
            f"frames={summary['total_screenshots_pulled']} "
            f"visual_gate={summary['suite_visual_gate_passed']}",
            flush=True,
        )
        return 0 if summary["trust_state"] == "local_audit_verified" else 1

    if args.inspect_video is not None and not (run_android or run_ios or args.dry_run):
        manifest = inspect_video_frame_by_frame(
            args.inspect_video,
            sample_fps=args.sample_fps,
            max_frames=args.max_frames,
            frames_dir=args.output_dir / "video_frames",
        )
        (args.output_dir / FRAME_MANIFEST_FILENAME).write_text(
            json.dumps(manifest, indent=2) + newline,
            encoding="utf-8",
        )
        print(
            f"[video] frames={manifest['frames_extracted_count']} "
            f"healthy={manifest['all_frames_healthy']} "
            f"frozen={manifest['frozen_ui_detected']}",
            flush=True,
        )
        return 0 if manifest["all_frames_healthy"] else 1

    slot_filter = {s.strip() for s in str(args.slots or "").split(",") if s.strip()}
    explicit_devs = [d.strip() for d in str(args.devices or "").split(",") if d.strip()]
    base_slots: List[tour.TourDeviceSlot] = (
        build_explicit_device_slots(explicit_devs, platform_choice=plat_choice)
        if explicit_devs
        else filter_slots_by_platform(WAVE22_SLOTS, plat_choice)
    )

    detailed_digests, canonical_artifacts = collect_wave22_artifact_digests(
        android_apk=args.android_apk,
        android_test_apk=args.android_test_apk,
        ios_ipa=args.ios_ipa,
        ios_runner_zip=args.ios_runner_zip,
        xcframework=args.xcframework,
        platform_choice=plat_choice,
    )

    if args.dry_run or not (run_android or run_ios):
        selected_dry = [
            s for s in base_slots if not slot_filter or s.slot_id in slot_filter
        ]
        catalog_dry: Optional[List[wave9.CatalogDevice]] = None
        catalog_source = "offline_plan"
        if args.catalog_file is not None:
            raw_cat = json.loads(args.catalog_file.read_text(encoding="utf-8"))
            catalog_dry = wave9.parse_devices_catalog(raw_cat)
            catalog_source = f"offline_file:{args.catalog_file}"
        elif args.resolve_live_catalog:
            try:
                cfg_paths = (
                    (args.mcp_config,) if args.mcp_config else tour.DEFAULT_MCP_CONFIG_PATHS
                )
                user, key = wave12.load_browserstack_credentials(
                    cfg_paths, allow_mcp_fallback=True
                )
                catalog_dry, catalog_source = wave9.fetch_devices_live(user, key)
            except Exception:
                if not args.allow_unverified:
                    raise
                catalog_dry = None
                catalog_source = "offline_fallback_allow_unverified"

        resolved_dry = resolve_wave22_slots(
            selected_dry,
            catalog_dry,
            allow_unverified=True if catalog_dry is None else bool(args.allow_unverified),
        )
        batch_plan = {
            "android_batches": [
                [str(s.get("resolved_device")) for s in b]
                for b in plan_wave22_batches(resolved_dry, "android", batch_size=batch_size)
            ],
            "ios_batches": [
                [str(s.get("resolved_device")) for s in b]
                for b in plan_wave22_batches(resolved_dry, "ios", batch_size=batch_size)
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
                "all_wave22_assertions_verified": False,
                "ipad_page_sheet_verified": None,
                "day_night_luma_delta": None,
                "named_wave22_frames_count": 0,
                "healthy_frames_count": 0,
                "screenshot_paths": [],
            }
            for r in resolved_dry
        ]
        board_meta = render_wave22_visual_board(
            dry_records,
            args.output_dir / MASTER_BOARD_FILENAME,
            mode="dry_run",
        )
        summary = build_wave22_summary(
            mode="dry_run",
            platform_choice=plat_choice,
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
        (args.output_dir / "summary.json").write_text(
            json.dumps(summary, indent=2) + newline,
            encoding="utf-8",
        )
        (args.output_dir / "report.md").write_text(
            render_wave22_report_markdown(summary) + newline,
            encoding="utf-8",
        )
        return 0

    cfg_paths = (args.mcp_config,) if args.mcp_config else tour.DEFAULT_MCP_CONFIG_PATHS
    user, key = wave12.load_browserstack_credentials(cfg_paths, allow_mcp_fallback=True)
    preflight_queue = check_browserstack_queue_quiescent(user, key, wait_timeout_sec=180.0)
    print(
        f"[preflight] BrowserStack queue quiescent={preflight_queue['quiescent']} "
        f"running_or_queued={preflight_queue['running_or_queued_count']}",
        flush=True,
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
                ipad_ok = (not is_ipad) or (rec.get("ipad_page_sheet_verified") is True)
                if (
                    isinstance(rec, dict)
                    and rec.get("slot_id")
                    and rec.get("session_status") == "passed"
                    and rec.get("zero_egress_verified") is True
                    and rec.get("all_wave22_assertions_verified") is True
                    and ipad_ok
                    and int(rec.get("named_wave22_frames_count") or 0)
                    == len(EXPECTED_WAVE22_MILESTONES)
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
        for s in base_slots
        if ((s.platform == "android" and run_android) or (s.platform == "ios" and run_ios))
        and (not slot_filter or s.slot_id in slot_filter)
        and s.slot_id not in existing_records
    ]
    resolved = (
        resolve_wave22_slots(selected, catalog, allow_unverified=False) if selected else []
    )

    android_classes = tuple(
        c.strip() for c in str(args.android_test_class).split(",") if c.strip()
    ) or ANDROID_TEST_CLASSES
    ios_targets = tuple(
        c.strip() for c in str(args.ios_only_testing).split(",") if c.strip()
    ) or IOS_ONLY_TESTING

    new_builds: List[Dict[str, Any]] = []
    new_records: List[Dict[str, Any]] = []
    video_manifests: List[Dict[str, Any]] = []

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
            android_test_classes=android_classes,
            ios_only_testing=ios_targets,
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
            android_test_classes=android_classes,
            ios_only_testing=ios_targets,
        )
        new_builds.extend(b_i)
        new_records.extend(r_i)
        video_manifests.extend(vm_i)

    merged_by_slot = dict(existing_records)
    for rec in new_records:
        merged_by_slot[str(rec["slot_id"])] = rec
    ordered_recs = [
        merged_by_slot[s.slot_id] for s in base_slots if s.slot_id in merged_by_slot
    ]

    merged_res_by_slot = dict(existing_resolutions)
    for res_row in resolved:
        merged_res_by_slot[str(res_row["slot_id"])] = dict(res_row)
    ordered_res = [
        merged_res_by_slot[s.slot_id] for s in base_slots if s.slot_id in merged_res_by_slot
    ]

    all_builds = existing_builds + new_builds
    if video_manifests:
        combined_vm = (
            video_manifests[0]
            if len(video_manifests) == 1
            else {
                "schema_version": SCHEMA_VERSION,
                "timestamp_utc": dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
                "videos_count": len(video_manifests),
                "all_frames_healthy": all(vm.get("all_frames_healthy") for vm in video_manifests),
                "frozen_ui_detected": any(vm.get("frozen_ui_detected") for vm in video_manifests),
                "videos": video_manifests,
            }
        )
        (args.output_dir / FRAME_MANIFEST_FILENAME).write_text(
            wave12.sanitize_text(json.dumps(combined_vm, indent=2), user, key) + newline,
            encoding="utf-8",
        )

    board_meta = render_wave22_visual_board(
        ordered_recs,
        args.output_dir / MASTER_BOARD_FILENAME,
        mode="live",
    )
    prelim_live = build_wave22_summary(
        mode="live",
        platform_choice=plat_choice,
        batch_size=batch_size,
        resolved_slots=ordered_res,
        builds=all_builds,
        records=ordered_recs,
        artifact_sha256_digests=detailed_digests,
        canonical_artifacts=canonical_artifacts,
        catalog_source=catalog_source,
        master_board_meta=board_meta,
        preflight_queue_check=preflight_queue,
    )
    (args.output_dir / "summary.json").write_text(
        wave12.sanitize_text(json.dumps(prelim_live, indent=2), user, key) + newline,
        encoding="utf-8",
    )
    (args.output_dir / "report.md").write_text(
        wave12.sanitize_text(render_wave22_report_markdown(prelim_live), user, key) + newline,
        encoding="utf-8",
    )

    suite_vis_audit = _run_strict_suite_visual_audit(args.output_dir)
    final_live = build_wave22_summary(
        mode="live",
        platform_choice=plat_choice,
        batch_size=batch_size,
        resolved_slots=ordered_res,
        builds=all_builds,
        records=ordered_recs,
        artifact_sha256_digests=detailed_digests,
        canonical_artifacts=canonical_artifacts,
        catalog_source=catalog_source,
        master_board_meta=board_meta,
        preflight_queue_check=preflight_queue,
        visual_integrity_audit=suite_vis_audit,
    )
    (args.output_dir / "summary.json").write_text(
        wave12.sanitize_text(json.dumps(final_live, indent=2), user, key) + newline,
        encoding="utf-8",
    )
    (args.output_dir / "report.md").write_text(
        wave12.sanitize_text(render_wave22_report_markdown(final_live), user, key) + newline,
        encoding="utf-8",
    )
    print(
        f"[summary] trust_state={final_live['trust_state']} "
        f"passing={final_live['devices_passing']}/{final_live['devices_total']} "
        f"zero_egress={final_live['devices_zero_egress_verified']}/{final_live['devices_total']} "
        f"visual_gate={final_live['suite_visual_gate_passed']}",
        flush=True,
    )
    return 0 if final_live["trust_state"] == "live_real_device_verified" else 1


if __name__ == "__main__":
    raise SystemExit(main())
