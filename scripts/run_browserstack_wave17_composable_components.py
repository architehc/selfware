#!/usr/bin/env python3
"""BrowserStack Wave 17 Multi-Device Visual Frame-by-Frame Verification Harness:
Composable Component Pipeline (`Workflows`, `Reminders`, `Productivity`, `GeneralCharts`).

Verifies all 16 composable mobile UI components across 4 diverse physical BrowserStack real
devices (`2` Android + `2` iOS/iPadOS, `MAX_CONCURRENT_SESSIONS = 2`, iPads isolated from
iPhones) with 6 named visual milestones per device (`24` primary milestone frames + dense
frame-by-frame MP4 video inspection) and strict `0 B` cloud/WAN egress verification:
  - Android (`Wave17ComposableComponentInstrumentedTest`):
      1. `android_pixel9_pro_flagship`: `Google Pixel 9 Pro-15.0` (phone)
      2. `android_tab_a9_plus_folio`: `Samsung Galaxy Tab A9 Plus-14.0` (`>= 600dp` 2-col Folio)
  - iOS / iPadOS (`Wave17ComposableComponentRealDeviceUITests`):
      3. `ios_iphone16_pro_dynamic_island`: `iPhone 16 Pro-18` (phone)
      4. `ipados_air13_folio_page`: `iPad Air 13 2025-18` (`13"` `1024x1366pt` `.presentationSizing(.page)`)

100% Python 3.9+ standard-library only (`--without-pip` bare-venv safe, zero f-string backslashes).
In-memory BrowserStack credentials only; zero secret persistence.
"""
from __future__ import annotations

import argparse
import datetime as dt
import hashlib
import json
import pathlib
import subprocess
import sys
import tempfile
import time
from typing import Any, Dict, List, Mapping, Optional, Sequence, Set, Tuple

SCRIPT_DIR = pathlib.Path(__file__).resolve().parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

import run_browserstack_realworld_conditions as rw  # noqa: E402
import run_browserstack_substrate_deep_visual_tour as tour  # noqa: E402
import run_browserstack_wave9_visual_craft as wave9  # noqa: E402
import run_browserstack_wave12_frontier_shield_and_care as wave12  # noqa: E402

SCHEMA_VERSION = "selfware-bs-wave17-composable-components/1.0"
SUITE_NAME = "browserstack_wave17_composable_components"
RECEIPT_MARKER = "SELFWARE_WAVE17_RECEIPT:"
MASTER_BOARD_FILENAME = "master_contact_sheet.png"
FRAME_MANIFEST_FILENAME = "frame_by_frame_manifest.json"
VERIFIED_COMPONENTS_RECEIPT_FILENAME = "verified_components_receipt.json"
MAX_CONCURRENT_SESSIONS = 2

MIN_DAY_NIGHT_LUMA_DELTA = 0.25
MIN_STATUS_BAR_CONTRAST = 2.2
FROZEN_FRAME_DELTA_THRESHOLD = 0.001

DEFAULT_ANDROID_APK = wave12.DEFAULT_ANDROID_APK
DEFAULT_ANDROID_TEST_APK = wave12.DEFAULT_ANDROID_TEST_APK
DEFAULT_IOS_IPA = pathlib.Path("/tmp/sw-wave17-ios-pkg/SelfwareSubstrate-ios-arm64.ipa")
DEFAULT_IOS_RUNNER_ZIP = pathlib.Path(
    "/tmp/sw-wave17-ios-pkg/SelfwareSubstrateRealDeviceUITests-Runner.zip"
)
DEFAULT_OUTPUT_DIR = pathlib.Path(
    "/Users/ivo/.gemini/antigravity-cli/brain/0a8a93c6-6a56-4772-a59f-dd2895532d84/"
    "browserstack_wave17_composable_components"
)

ANDROID_TEST_CLASSES: Tuple[str, ...] = (
    "design.selfware.substrate.Wave17ComposableComponentInstrumentedTest",
)
IOS_ONLY_TESTING: Tuple[str, ...] = (
    "SelfwareSubstrateRealDeviceUITests/Wave17ComposableComponentRealDeviceUITests",
)

EXPECTED_WAVE17_MILESTONES: Tuple[str, ...] = (
    "01_comp_workflows_dag_day",
    "02_comp_reminders_schedule_day",
    "03_comp_productivity_focus_night",
    "04_comp_general_charts_multi_series_night",
    "05_comp_multi_domain_composer_folio_day",
    "06_comp_airgap_zero_egress_verified",
)

DAY_MILESTONES: Tuple[str, ...] = (
    "01_comp_workflows_dag_day",
    "02_comp_reminders_schedule_day",
    "05_comp_multi_domain_composer_folio_day",
)

NIGHT_MILESTONES: Tuple[str, ...] = (
    "03_comp_productivity_focus_night",
    "04_comp_general_charts_multi_series_night",
)

CANONICAL_COMPONENTS_16: Tuple[Tuple[str, str, str], ...] = (
    ("wf_trigger_gate", "workflows", "01_comp_workflows_dag_day"),
    ("wf_taint_airlock", "workflows", "01_comp_workflows_dag_day"),
    ("wf_human_signoff", "workflows", "01_comp_workflows_dag_day"),
    ("wf_snapshot_commit", "workflows", "01_comp_workflows_dag_day"),
    ("rem_cadence_alarm", "reminders", "02_comp_reminders_schedule_day"),
    ("rem_grace_snooze", "reminders", "02_comp_reminders_schedule_day"),
    ("rem_single_pin", "reminders", "02_comp_reminders_schedule_day"),
    ("rem_biometric_nudge", "reminders", "02_comp_reminders_schedule_day"),
    ("prod_inbox_triage", "productivity", "03_comp_productivity_focus_night"),
    ("prod_focus_timer", "productivity", "03_comp_productivity_focus_night"),
    ("prod_checklist_anvil", "productivity", "03_comp_productivity_focus_night"),
    ("prod_budget_tally", "productivity", "03_comp_productivity_focus_night"),
    ("chart_workflow_spark", "general_charts", "04_comp_general_charts_multi_series_night"),
    ("chart_focus_line", "general_charts", "04_comp_general_charts_multi_series_night"),
    ("chart_habit_bars", "general_charts", "04_comp_general_charts_multi_series_night"),
    ("chart_budget_progress", "general_charts", "04_comp_general_charts_multi_series_night"),
)

CANONICAL_COMPONENT_IDS: Tuple[str, ...] = tuple(c[0] for c in CANONICAL_COMPONENTS_16)
COMPONENT_DOMAIN_MAP: Dict[str, str] = {c[0]: c[1] for c in CANONICAL_COMPONENTS_16}
COMPONENT_MILESTONE_MAP: Dict[str, str] = {c[0]: c[2] for c in CANONICAL_COMPONENTS_16}

WAVE17_SLOTS: Tuple[tour.TourDeviceSlot, ...] = (
    tour.TourDeviceSlot(
        slot_id="android_pixel9_pro_flagship",
        platform="android",
        device_group="dg7_android_flagship_vulkan",
        role="Google Pixel 9 Pro Android 15 OLED Flagship — Composable Components Pipeline",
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
        slot_id="android_tab_a9_plus_folio",
        platform="android",
        device_group="dg5_android_floor_tablet",
        role="Samsung Galaxy Tab A9 Plus Android 14 (>=600dp) — 2-Column Tablet Folio Spread",
        form_factor="tablet",
        preferred="Samsung Galaxy Tab A9 Plus-14.0",
        fallbacks=("Samsung Galaxy Tab S9-13.0", "Samsung Galaxy Tab S8-12.0"),
        min_os_major=12,
    ),
    tour.TourDeviceSlot(
        slot_id="ios_iphone16_pro_dynamic_island",
        platform="ios",
        device_group="dg3_ios_flagship_sme2",
        role="iPhone 16 Pro iOS 18 Dynamic Island OLED — Composable Components Pipeline",
        form_factor="phone",
        preferred="iPhone 16 Pro-18",
        fallbacks=("iPhone 16-18", "iPhone 15 Pro-17"),
        min_os_major=16,
    ),
    tour.TourDeviceSlot(
        slot_id="ipados_air13_folio_page",
        platform="ios",
        device_group="dg4_ios_pro_tablet_m5",
        role="13in iPad Air 13 2025 iPadOS 18 — 1024x1366pt 2-Column Folio Spread & .presentationSizing(.page)",
        form_factor="tablet",
        preferred="iPad Air 13 2025-18",
        fallbacks=(
            "iPad Air 6-17",
            "iPad Pro 13 2024-18",
            "iPad Air 13 2024-17",
            "iPad Pro 13 2025-26",
        ),
        min_os_major=16,
    ),
)


def clamp_batch_size(batch_size: int) -> int:
    """Strictly enforce BrowserStack concurrency safety (`1 <= batch_size <= 2`)."""
    return max(1, min(MAX_CONCURRENT_SESSIONS, int(batch_size)))


def resolve_wave17_slots(
    slots: Sequence[tour.TourDeviceSlot],
    catalog: Optional[Sequence[wave9.CatalogDevice]],
    *,
    allow_unverified: bool = False,
) -> List[Dict[str, Any]]:
    """Resolve Wave 17 target device slots against BrowserStack's catalog."""
    return tour.resolve_device_slots(slots, catalog, allow_unverified=allow_unverified)


def plan_wave17_batches(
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


def build_wave17_payload(
    *,
    platform: str,
    devices: Sequence[str],
    app_url: str,
    test_suite_url: str,
    network_profile: Optional[str] = "airplane-mode",
    batch_index: int = 1,
) -> Dict[str, Any]:
    """Construct BrowserStack Espresso v2 or XCUITest v2 payload for Wave 17."""
    plat = platform.strip().lower()
    if plat not in ("android", "ios"):
        raise ValueError(f"Unsupported platform: {platform}")
    capped = list(devices)[:MAX_CONCURRENT_SESSIONS]
    if not capped:
        raise ValueError(f"At least one {plat} device is required.")

    has_ipad = plat == "ios" and any("ipad" in d.lower() for d in capped)
    resolved_net = (
        None
        if (network_profile is None or has_ipad)
        else rw.normalize_network_profile_for_platform(network_profile, plat)
    )

    env_params: Dict[str, str] = {
        "SELFWARE_QA_PROFILE": "wave17_composable_components",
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
        "project": f"Selfware-v0.9.17-Wave17ComposableComponents-{plat.upper()}",
        "buildTag": f"wave17-composable-components-{plat}-b{batch_index}",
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
    """Match a Wave 17 receipt strictly to its corresponding BrowserStack testcase."""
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
    if "composable" in suite_raw or "wave17" in suite_raw:
        for tc in tcs:
            cand = str(tc.get("name") or tc.get("test") or "").strip().lower()
            if "test01" in cand or "composable" in cand or "wave17" in cand:
                return tc

    return tcs[idx] if 0 <= idx < len(tcs) else tcs[-1]


# ---------------------------------------------------------------------------
# Pure-Stdlib Frame Visual Inspection, Status-Bar Contrast & Frozen Detector
# ---------------------------------------------------------------------------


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


def analyze_wave17_frame(
    png_path: pathlib.Path,
    *,
    crop_pillarbox: bool = True,
    min_status_bar_contrast: float = MIN_STATUS_BAR_CONTRAST,
) -> Dict[str, Any]:
    """Run pure-stdlib PNG decoding, pillarbox crop, luma, status-bar contrast & SHA-256."""
    raw = png_path.read_bytes()
    sha256_hex = hashlib.sha256(raw).hexdigest()
    decoded = wave9.decode_png_bytes(raw)
    cropped = wave9.crop_black_pillarbox(decoded) if crop_pillarbox else decoded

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


def evaluate_day_night_and_transitions(
    frame_audits: Sequence[Mapping[str, Any]],
    *,
    crop_pillarbox: bool = True,
    min_day_night_delta: float = MIN_DAY_NIGHT_LUMA_DELTA,
    require_day_night_delta: bool = True,
) -> Dict[str, Any]:
    """Compute Day-vs-Night luminance delta and consecutive frame pixel-change transitions."""
    day_set = {m.lower() for m in DAY_MILESTONES}
    night_set = {m.lower() for m in NIGHT_MILESTONES}

    day_lumas: List[float] = []
    night_lumas: List[float] = []
    all_lumas: List[float] = []
    for fa in frame_audits:
        stem = str(fa.get("name") or "").lower()
        y_val = float(fa.get("mean_luminance") or 0.0)
        all_lumas.append(y_val)
        if stem in day_set or stem.endswith("_day"):
            day_lumas.append(y_val)
        elif stem in night_set or stem.endswith("_night"):
            night_lumas.append(y_val)

    if day_lumas and night_lumas:
        delta_y = round((sum(day_lumas) / len(day_lumas)) - (sum(night_lumas) / len(night_lumas)), 4)
        delta_mode = "named_day_vs_night_milestones"
    elif len(all_lumas) >= 2:
        delta_y = round(max(all_lumas) - min(all_lumas), 4)
        delta_mode = "video_luma_span"
    else:
        delta_y = 0.0
        delta_mode = "insufficient_frames"

    day_night_pass = (delta_y >= min_day_night_delta) if require_day_night_delta else True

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
        if img_prev is not None and img_cur is not None:
            px_delta = compute_frame_pixel_delta(img_prev, img_cur)
        else:
            px_delta = 0.0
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

    is_named_sequence = bool(day_lumas or night_lumas)
    if len(decoded_list) < 2:
        frozen_detected = False
    elif is_named_sequence:
        # Distinct interactive milestone screenshots must differ between steps
        frozen_detected = bool(zero_change_pairs)
    else:
        # Dense video frames may hold for 1-2s on a milestone, but cannot be globally frozen
        frozen_detected = bool(deltas) and max(deltas) < FROZEN_FRAME_DELTA_THRESHOLD

    return {
        "day_night_luminance_delta": delta_y,
        "day_night_delta_mode": delta_mode,
        "day_night_delta_pass": day_night_pass,
        "max_adjacent_pixel_delta": max(deltas) if deltas else 0.0,
        "min_adjacent_pixel_delta": min(deltas) if deltas else 0.0,
        "frozen_ui_detected": frozen_detected,
        "zero_change_transitions": zero_change_pairs,
        "transitions": transitions,
    }


def extract_wave17_named_frames(
    mp4_path: pathlib.Path,
    tcs: Sequence[Mapping[str, Any]],
    receipts: Sequence[Mapping[str, Any]],
    shots_dir: pathlib.Path,
    dur: float,
    *,
    crop_pillarbox: bool = True,
) -> List[pathlib.Path]:
    """Extract and pillarbox-crop all 6 named Wave 17 PNGs aligned by testcase & luminance."""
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
            with tempfile.TemporaryDirectory(prefix="sw_w17_align_") as td:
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

            with tempfile.TemporaryDirectory(prefix="sw_w17_pick_") as pick_td:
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

            out_png = shots_dir / f"{ms_name}.png"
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
    min_day_night_delta: float = MIN_DAY_NIGHT_LUMA_DELTA,
    min_status_bar_contrast: float = MIN_STATUS_BAR_CONTRAST,
    require_day_night_delta: bool = True,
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
            "day_night_luminance_delta": 0.0,
            "day_night_delta_pass": False,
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
        temp_ctx = tempfile.TemporaryDirectory(prefix="sw_w17_frames_")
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
        blank_cnt = 0
        low_sb_cnt = 0

        for idx, fp in enumerate(frame_files, 1):
            audit = analyze_wave17_frame(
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

            if audit["blank_frame_detected"]:
                blank_cnt += 1
            if not audit["status_bar_contrast_ok"]:
                low_sb_cnt += 1

            entry = dict(audit)
            entry["frame_index"] = idx
            entry["timestamp_sec"] = round(seek_start + (idx - 1) / eff_fps, 2)
            entry["adjacent_pixel_delta"] = adj_delta
            frame_entries.append(entry)

        lumas = [float(f["mean_luminance"]) for f in frame_entries]
        luma_span = round((max(lumas) - min(lumas)) if len(lumas) >= 2 else 0.0, 4)
        day_night_pass = (luma_span >= min_day_night_delta) if require_day_night_delta else True
        frozen_ui = bool(len(frame_entries) >= 2 and deltas and max(deltas) < FROZEN_FRAME_DELTA_THRESHOLD)

        # Distinguish a strictly leading OS cold-start LaunchScreen / Activity launch splash
        # (`frame_index == 1..k`, k <= 3, timestamp_sec <= 10.5, ZERO preceding non-blank
        # frames, and all subsequent >= 5 frames non-blank) from any mid-run blank crash.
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
        if require_day_night_delta and not day_night_pass:
            violations.append(
                f"day_night_luminance_delta={luma_span}_below_{min_day_night_delta}"
            )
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
            "day_night_luminance_delta": luma_span,
            "day_night_delta_pass": day_night_pass,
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


# ---------------------------------------------------------------------------
# Receipt Parsing (`SELFWARE_WAVE17_RECEIPT:` & Per-Component Verification)
# ---------------------------------------------------------------------------


def _normalize_component_checks(raw_checks: Any) -> Dict[str, Dict[str, Any]]:
    normalized: Dict[str, Dict[str, Any]] = {}
    if isinstance(raw_checks, Mapping):
        items = []
        for k, v in raw_checks.items():
            if isinstance(v, Mapping):
                row = dict(v)
                row.setdefault("component_id", str(k))
                items.append(row)
    elif isinstance(raw_checks, list):
        items = [dict(v) for v in raw_checks if isinstance(v, Mapping)]
    else:
        items = []

    for item in items:
        cid = str(item.get("component_id") or "").strip()
        if not cid:
            continue
        domain = str(item.get("domain") or COMPONENT_DOMAIN_MAP.get(cid, "unknown")).strip()
        milestone = str(
            item.get("milestone") or COMPONENT_MILESTONE_MAP.get(cid, "01_comp_workflows_dag_day")
        ).strip()
        rendered_ok = item.get("rendered_ok") is True
        contrast_ok = (
            item.get("contrast_ok") is True
            if "contrast_ok" in item
            else item.get("wcag_contrast_pass") is True
        )
        hit_target_ok = item.get("hit_target_ok") is True
        touch_viols = int(item.get("touch_target_violations_count") or (0 if hit_target_ok else 1))
        clipped = int(item.get("clipped_elements_count") or 0)
        egress = int(item.get("egress_bytes") or 0)
        blank = item.get("blank_frame_detected") is True
        normalized[cid] = {
            "component_id": cid,
            "domain": domain,
            "milestone": milestone,
            "rendered_ok": rendered_ok,
            "contrast_ok": contrast_ok,
            "wcag_contrast_pass": contrast_ok,
            "hit_target_ok": hit_target_ok,
            "touch_target_violations_count": touch_viols,
            "clipped_elements_count": clipped,
            "egress_bytes": egress,
            "blank_frame_detected": blank,
        }
    return normalized


def _reassemble_chunked_receipts(combined: str) -> List[Dict[str, Any]]:
    """Reassemble `SELFWARE_WAVE17_RECEIPT_PART:<idx>/<total>:<chunk>` lines if logcat split a large JSON."""
    part_marker = "SELFWARE_WAVE17_RECEIPT_PART:"
    parts: Dict[int, Tuple[int, str]] = {}
    for line in combined.splitlines():
        pos = line.find(part_marker)
        if pos < 0:
            continue
        rest = line[pos + len(part_marker) :]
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


def parse_wave17_logs(
    log_texts: Sequence[str],
    *,
    require_tablet_folio_spread: bool = False,
) -> Dict[str, Any]:
    """Parse `SELFWARE_WAVE17_RECEIPT:` JSON lines, all 16 `component_checks`, and `TrafficStats`."""
    combined = "\n".join(t for t in log_texts if t)
    raw_receipts = wave9.extract_balanced_json_after(combined, RECEIPT_MARKER)
    if not raw_receipts:
        raw_receipts = _reassemble_chunked_receipts(combined)
    traffic_deltas = [int(m.group(1)) for m in wave9.TRAFFICSTATS_RE.finditer(combined)]

    dedup_receipts: List[Dict[str, Any]] = []
    seen_sigs: Set[str] = set()
    for r in raw_receipts:
        if not isinstance(r, dict):
            continue
        sig = (
            f"{r.get('suite')}:{r.get('testcase_name')}:"
            f"{len(r.get('milestones') or [])}:{len(r.get('component_checks') or [])}"
        )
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
    tablet_spread = False
    merged_components: Dict[str, Dict[str, Any]] = {}
    verified_ids_seen: Set[str] = set()

    if not dedup_receipts:
        violations.append("missing_wave17_receipt")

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
        if r.get("tablet_two_column_folio_spread_detected") is True:
            tablet_spread = True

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
                if a_val is False:
                    violations.append(f"assertion_failed:{a_key}=false")

        for ms in r.get("milestones") or []:
            if isinstance(ms, dict) and ms.get("name"):
                nm = wave9.slugify(str(ms["name"]))
                if nm not in logged_set:
                    logged_set.add(nm)
                    logged_milestones.append(nm)

        for vid in r.get("verified_component_ids") or []:
            svid = str(vid).strip()
            if svid:
                verified_ids_seen.add(svid)

        comp_map = _normalize_component_checks(r.get("component_checks"))
        merged_components.update(comp_map)

    if dedup_receipts:
        for expected_ms in EXPECTED_WAVE17_MILESTONES:
            if expected_ms not in logged_set:
                violations.append(f"missing_milestone:{expected_ms}")
        if require_tablet_folio_spread and not tablet_spread:
            violations.append("tablet_missing_two_column_folio_spread")

        for cid in CANONICAL_COMPONENT_IDS:
            chk = merged_components.get(cid)
            if chk is None:
                violations.append(f"missing_component_check:{cid}")
                continue
            if not chk["rendered_ok"]:
                violations.append(f"component_not_rendered:{cid}")
            if not chk["contrast_ok"]:
                violations.append(f"component_low_contrast:{cid}")
            if not chk["hit_target_ok"] or chk["touch_target_violations_count"] > 0:
                violations.append(f"component_touch_violation:{cid}")
            if chk["clipped_elements_count"] > 0:
                violations.append(f"component_clipped:{cid}")
            if chk["egress_bytes"] > 0:
                egress_vals.append(chk["egress_bytes"])
                violations.append(f"component_egress_nonzero:{cid}={chk['egress_bytes']}")
            if chk["blank_frame_detected"]:
                violations.append(f"component_blank_frame:{cid}")
            if verified_ids_seen and cid not in verified_ids_seen:
                violations.append(f"component_not_in_verified_ids:{cid}")

    has_proof = bool(dedup_receipts) and (
        bool(egress_vals)
        or all(r.get("zero_egress_verified") is True for r in dedup_receipts)
    )
    ambient_egress = max(egress_vals) if egress_vals else (0 if has_proof else None)
    zero_ok = bool(has_proof and ambient_egress == 0 and not violations)
    all_6_logged = all(m in logged_set for m in EXPECTED_WAVE17_MILESTONES)
    all_16_ok = (
        bool(dedup_receipts)
        and len(merged_components) >= len(CANONICAL_COMPONENT_IDS)
        and all(
            cid in merged_components
            and merged_components[cid]["rendered_ok"]
            and merged_components[cid]["contrast_ok"]
            and merged_components[cid]["hit_target_ok"]
            and merged_components[cid]["clipped_elements_count"] == 0
            and merged_components[cid]["egress_bytes"] == 0
            and not merged_components[cid]["blank_frame_detected"]
            for cid in CANONICAL_COMPONENT_IDS
        )
    )
    all_assertions_ok = bool(dedup_receipts) and all_16_ok and all_6_logged and not violations

    return {
        "receipts": dedup_receipts,
        "receipts_count": len(dedup_receipts),
        "traffic_stats_deltas": traffic_deltas,
        "ambient_egress_bytes": ambient_egress,
        "zero_egress_verified": zero_ok,
        "all_wave17_assertions_verified": all_assertions_ok,
        "all_16_components_checked": all_16_ok,
        "verified_component_ids": sorted(
            cid for cid in CANONICAL_COMPONENT_IDS if cid in merged_components
        ),
        "component_checks": merged_components,
        "milestone_names": logged_milestones,
        "all_6_milestones_logged": all_6_logged,
        "tablet_two_column_folio_spread_detected": tablet_spread,
        "violations": violations,
    }


def build_verified_components_receipt(
    device_records: Sequence[Mapping[str, Any]],
    *,
    mode: str,
    timestamp_utc: Optional[str] = None,
    extra_violations: Sequence[str] = (),
) -> Dict[str, Any]:
    """Cross-reference receipt `component_checks`, visual frame health & video manifest into
    `verified_components_receipt.json` (consumed directly by R3 dataset generation).
    """
    ts = timestamp_utc or dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    has_devices = bool(device_records)
    per_component: Dict[str, Dict[str, Any]] = {}
    verified_ids: List[str] = []
    failed_ids: List[str] = []
    global_violations: List[str] = list(extra_violations)

    for rec in device_records:
        for v in rec.get("violations") or []:
            global_violations.append(f"{rec.get('slot_id') or rec.get('device_key')}:{v}")

    for cid, domain, default_ms in CANONICAL_COMPONENTS_16:
        devices_covered: List[str] = []
        frame_hashes: List[str] = []
        frame_paths: List[str] = []
        comp_violations: List[str] = []
        rendered_ok = has_devices and mode != "dry_run"
        contrast_ok = has_devices and mode != "dry_run"
        hit_target_ok = has_devices and mode != "dry_run"
        blank_detected = False
        frozen_detected = False
        sb_ok = has_devices and mode != "dry_run"
        max_clipped = 0
        max_touch_viols = 0
        max_egress = 0

        if mode == "dry_run":
            per_component[cid] = {
                "component_id": cid,
                "domain": domain,
                "milestone": default_ms,
                "verified": False,
                "rendered_ok": False,
                "contrast_ok": False,
                "wcag_contrast_pass": False,
                "hit_target_ok": False,
                "blank_frame_detected": False,
                "frozen_frame_detected": False,
                "status_bar_contrast_ok": False,
                "clipped_elements_count": 0,
                "touch_target_violations_count": 0,
                "egress_bytes": 0,
                "devices_covered": [],
                "device_count": 0,
                "frame_hashes": [],
                "frame_paths": [],
                "violations": ["dry_run_not_executed"],
            }
            failed_ids.append(cid)
            continue

        for rec in device_records:
            dev_id = str(rec.get("device_key") or rec.get("slot_id") or "unknown")
            checks = rec.get("component_checks") or {}
            chk = checks.get(cid)
            if not isinstance(chk, Mapping):
                comp_violations.append(f"{dev_id}:missing_component_check")
                rendered_ok = False
                contrast_ok = False
                hit_target_ok = False
                continue

            devices_covered.append(dev_id)
            if not chk.get("rendered_ok"):
                rendered_ok = False
                comp_violations.append(f"{dev_id}:rendered_ok=false")
            if not chk.get("contrast_ok", chk.get("wcag_contrast_pass")):
                contrast_ok = False
                comp_violations.append(f"{dev_id}:wcag_contrast_pass=false")
            if not chk.get("hit_target_ok"):
                hit_target_ok = False
                comp_violations.append(f"{dev_id}:hit_target_ok=false")

            t_viols = int(chk.get("touch_target_violations_count") or 0)
            c_cnt = int(chk.get("clipped_elements_count") or 0)
            eg_b = int(chk.get("egress_bytes") or 0)
            max_touch_viols = max(max_touch_viols, t_viols)
            max_clipped = max(max_clipped, c_cnt)
            max_egress = max(max_egress, eg_b)
            if t_viols > 0:
                comp_violations.append(f"{dev_id}:touch_target_violations={t_viols}")
            if c_cnt > 0:
                comp_violations.append(f"{dev_id}:clipped_elements={c_cnt}")
            if eg_b > 0:
                comp_violations.append(f"{dev_id}:egress_bytes={eg_b}")
            if chk.get("blank_frame_detected") is True:
                blank_detected = True
                comp_violations.append(f"{dev_id}:receipt_blank_frame")

            # Cross-reference device egress & tablet spread & frame audits
            if rec.get("zero_egress_verified") is not True:
                comp_violations.append(f"{dev_id}:device_egress_unverified")
            dev_eg = rec.get("ambient_egress_bytes")
            if isinstance(dev_eg, int) and dev_eg > 0:
                max_egress = max(max_egress, dev_eg)
                comp_violations.append(f"{dev_id}:device_egress={dev_eg}")

            if rec.get("frozen_ui_detected") is True:
                frozen_detected = True
                comp_violations.append(f"{dev_id}:frozen_ui_detected")
            if rec.get("day_night_delta_pass") is False:
                contrast_ok = False
                comp_violations.append(f"{dev_id}:day_night_delta_collapsed")

            ms_name = str(chk.get("milestone") or default_ms).lower()
            audits = rec.get("screenshot_audits") or []
            matched_audit = next(
                (a for a in audits if str(a.get("name") or "").lower() == ms_name),
                None,
            )
            if matched_audit is None:
                comp_violations.append(f"{dev_id}:missing_milestone_frame:{ms_name}")
                sb_ok = False
            else:
                if matched_audit.get("sha256"):
                    frame_hashes.append(str(matched_audit["sha256"]))
                if matched_audit.get("path"):
                    frame_paths.append(str(matched_audit["path"]))
                if matched_audit.get("blank_frame_detected") or not matched_audit.get(
                    "non_blank_healthy"
                ):
                    blank_detected = True
                    comp_violations.append(f"{dev_id}:blank_milestone_frame:{ms_name}")
                if not matched_audit.get("status_bar_contrast_ok", True):
                    sb_ok = False
                    comp_violations.append(f"{dev_id}:low_status_bar_contrast:{ms_name}")

        is_verified = (
            has_devices
            and len(devices_covered) == len(device_records)
            and rendered_ok
            and contrast_ok
            and hit_target_ok
            and sb_ok
            and not blank_detected
            and not frozen_detected
            and max_clipped == 0
            and max_touch_viols == 0
            and max_egress == 0
            and not comp_violations
            and not extra_violations
        )
        if is_verified:
            verified_ids.append(cid)
        else:
            failed_ids.append(cid)

        per_component[cid] = {
            "component_id": cid,
            "domain": domain,
            "milestone": default_ms,
            "verified": is_verified,
            "rendered_ok": rendered_ok,
            "contrast_ok": contrast_ok,
            "wcag_contrast_pass": contrast_ok,
            "hit_target_ok": hit_target_ok,
            "blank_frame_detected": blank_detected,
            "frozen_frame_detected": frozen_detected,
            "status_bar_contrast_ok": sb_ok,
            "clipped_elements_count": max_clipped,
            "touch_target_violations_count": max_touch_viols,
            "egress_bytes": max_egress,
            "devices_covered": devices_covered,
            "device_count": len(devices_covered),
            "frame_hashes": frame_hashes,
            "frame_paths": frame_paths,
            "violations": comp_violations,
        }

    all_16_ok = (
        has_devices
        and len(verified_ids) == len(CANONICAL_COMPONENT_IDS)
        and not global_violations
        and all(str(r.get("session_status") or "").lower() == "passed" for r in device_records)
    )
    if mode == "dry_run":
        trust_state = "dry_run_plan_only"
    elif mode == "audit":
        trust_state = "local_audit_verified" if all_16_ok else "fail_closed"
    else:
        trust_state = "live_real_device_verified" if all_16_ok else "fail_closed"

    day_night_deltas = [
        float(r["day_night_luminance_delta"])
        for r in device_records
        if isinstance(r.get("day_night_luminance_delta"), (int, float))
    ]
    min_dn_delta = round(min(day_night_deltas), 4) if day_night_deltas else 0.0
    dn_pass = bool(device_records) and all(
        r.get("day_night_delta_pass") is True for r in device_records
    )
    any_frozen = any(r.get("frozen_ui_detected") is True for r in device_records)
    zero_eg_all = bool(device_records) and all(
        r.get("zero_egress_verified") is True for r in device_records
    )

    return {
        "schema_version": SCHEMA_VERSION,
        "suite": SUITE_NAME,
        "timestamp_utc": ts,
        "mode": mode,
        "trust_state": trust_state,
        "all_16_components_verified": all_16_ok,
        "verified_components_count": len(verified_ids),
        "total_components_count": len(CANONICAL_COMPONENT_IDS),
        "verified_component_ids": verified_ids,
        "failed_component_ids": failed_ids,
        "devices_verified": [
            str(r.get("device_key") or r.get("slot_id") or "")
            for r in device_records
            if str(r.get("session_status") or "").lower() == "passed"
        ],
        "day_night_luminance_delta": min_dn_delta,
        "day_night_delta_pass": dn_pass,
        "frozen_ui_detected": any_frozen,
        "zero_egress_verified": zero_eg_all,
        "violations": global_violations,
        "components": per_component,
        "component_checks": [per_component[cid] for cid in CANONICAL_COMPONENT_IDS],
    }


def render_wave17_master_contact_sheet(
    device_records: Sequence[Mapping[str, Any]],
    output_path: pathlib.Path,
    *,
    mode: str = "live",
    timestamp_utc: Optional[str] = None,
) -> Dict[str, Any]:
    """Compose pure-Python stdlib PNG contact sheet (`master_contact_sheet.png`)."""
    ts = timestamp_utc or dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%d %H:%M UTC")
    cols_per_device = len(EXPECTED_WAVE17_MILESTONES)
    tile_w, tile_h = 264, 420
    pad_x, pad_y = 16, 18
    row_header_h = 46
    row_h = row_header_h + tile_h + 40
    margin_x = 24
    header_h = 114
    width = margin_x * 2 + cols_per_device * tile_w + (cols_per_device - 1) * pad_x
    rows = max(1, len(device_records))
    height = header_h + rows * (row_h + pad_y) + 48

    bg = (16, 18, 16)
    panel = (24, 28, 25)
    tile_bg = (32, 37, 33)
    border = (122, 108, 77)
    fg = (244, 239, 228)
    muted = (189, 181, 162)
    green = (45, 190, 142)
    amber = (223, 180, 90)
    rose = (224, 109, 88)

    c = wave9._Canvas(width, height, bg)
    c.fill_rect(margin_x, 18, width - margin_x, 98, panel)
    c.stroke_rect(margin_x, 18, width - margin_x, 98, border, t=1)
    c.draw_text(
        margin_x + 18,
        30,
        "SELFWARE WAVE 17 COMPOSABLE COMPONENTS: MULTI-DEVICE VISUAL BOARD (16 COMPONENTS)",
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
        f"FRAMES: {total_shots} | 0 B EGRESS: {zero_cnt}/{len(device_records)} | {ts}"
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
        spread_tag = " | 2-COL FOLIO" if rec.get("tablet_two_column_folio_spread_detected") else ""
        c.draw_text(
            margin_x + 16,
            ry + 14,
            f"{plat} ({ff}) | {dev_label}{spread_tag}",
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
        for col_idx, expected_name in enumerate(EXPECTED_WAVE17_MILESTONES):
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
        f"SCHEMA {SCHEMA_VERSION} | BATCH_SIZE <= {MAX_CONCURRENT_SESSIONS} | 16 COMPONENTS | 0 B EGRESS",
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


def build_wave17_summary(
    *,
    mode: str,
    batch_size: int,
    resolved_slots: Sequence[Mapping[str, Any]],
    builds: Sequence[Mapping[str, Any]],
    records: Sequence[Mapping[str, Any]],
    catalog_source: Optional[str] = None,
    master_board_meta: Optional[Mapping[str, Any]] = None,
    verified_receipt: Optional[Mapping[str, Any]] = None,
    batch_plan: Optional[Mapping[str, Any]] = None,
) -> Dict[str, Any]:
    """Assemble `summary.json` with strict zero-egress, Day/Night, frozen-UI & 16-component gates."""
    ts = dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    total = len(records)
    passing = sum(
        1 for r in records if str(r.get("session_status", "")).lower() == "passed"
    )
    zero_eg = sum(1 for r in records if r.get("zero_egress_verified") is True)
    full_6_frames = sum(
        1
        for r in records
        if int(r.get("named_wave17_frames_count") or 0) == len(EXPECTED_WAVE17_MILESTONES)
    )
    tablets_total = sum(
        1 for r in records if str(r.get("form_factor") or "").lower() == "tablet"
    )
    tablets_spread_ok = sum(
        1
        for r in records
        if str(r.get("form_factor") or "").lower() == "tablet"
        and r.get("tablet_two_column_folio_spread_detected") is True
    )
    all_tablets_spread_ok = bool(tablets_total == 0 or tablets_spread_ok == tablets_total)
    total_frames = sum(len(r.get("screenshot_paths") or []) for r in records)
    healthy_frames = sum(int(r.get("healthy_frames_count") or 0) for r in records)
    all_16_ok = bool(verified_receipt and verified_receipt.get("all_16_components_verified") is True)

    if mode == "dry_run":
        trust = "dry_run_plan_only"
    elif mode == "audit":
        all_ok = (
            total > 0
            and passing == total
            and zero_eg == total
            and full_6_frames == total
            and all_tablets_spread_ok
            and all_16_ok
        )
        trust = "local_audit_verified" if all_ok else "fail_closed"
    else:
        all_ok = (
            total > 0
            and passing == total
            and zero_eg == total
            and full_6_frames == total
            and all_tablets_spread_ok
            and all_16_ok
        )
        trust = "live_real_device_verified" if all_ok else "live_partial_or_failed"

    return {
        "schema_version": SCHEMA_VERSION,
        "suite": SUITE_NAME,
        "timestamp_utc": ts,
        "mode": mode,
        "trust_state": trust,
        "catalog_source": catalog_source,
        "concurrency_limit": batch_size,
        "expected_milestones_per_device": list(EXPECTED_WAVE17_MILESTONES),
        "canonical_components_16": list(CANONICAL_COMPONENT_IDS),
        "all_16_components_verified": all_16_ok,
        "devices_total": total,
        "devices_passing": passing,
        "devices_zero_egress_verified": zero_eg,
        "all_devices_zero_egress_verified": bool(total > 0 and zero_eg == total),
        "tablets_total": tablets_total,
        "tablets_two_column_folio_spread_verified": tablets_spread_ok,
        "all_tablets_two_column_folio_spread_verified": all_tablets_spread_ok,
        "devices_all_6_frames_captured": full_6_frames,
        "total_screenshots_pulled": total_frames,
        "total_healthy_frames": healthy_frames,
        "batch_plan": dict(batch_plan) if batch_plan else None,
        "master_contact_sheet": dict(master_board_meta) if master_board_meta else None,
        "device_resolution": list(resolved_slots),
        "builds": list(builds),
        "devices": list(records),
    }


def render_wave17_report_markdown(
    summary: Mapping[str, Any],
    verified_receipt: Optional[Mapping[str, Any]] = None,
) -> str:
    """Render structured `report.md` summarizing devices, 6 milestones, and 16 components."""
    tot = summary.get("devices_total", 0)
    tab_tot = summary.get("tablets_total", 0)
    tab_ok = summary.get("tablets_two_column_folio_spread_verified", 0)
    lines: List[str] = [
        "# Wave 17 Multi-Device BrowserStack Visual Verification Report",
        "",
        "## Composable Component Pipeline (`Workflows`, `Reminders`, `Productivity`, `GeneralCharts`)",
        "",
        f"- **Schema Version:** `{summary.get('schema_version')}`",
        f"- **Mode / Trust State:** `{summary.get('mode')}` / `{summary.get('trust_state')}`",
        f"- **Timestamp (UTC):** `{summary.get('timestamp_utc')}`",
        f"- **Concurrency Cap:** `batch_size <= {summary.get('concurrency_limit')}` (`MAX_CONCURRENT_SESSIONS = 2`, iPads isolated from iPhones)",
        f"- **Physical Devices Passing:** `{summary.get('devices_passing')}/{tot}`",
        f"- **All 16 Components Visually Verified:** `{summary.get('all_16_components_verified')}`",
        f"- **Devices Zero Egress Verified (`0 B` Cloud/WAN TX):** `{summary.get('devices_zero_egress_verified')}/{tot}` (`all_devices_zero_egress_verified = {summary.get('all_devices_zero_egress_verified')}`)",
        f"- **Tablets 2-Column Folio Spread Verified:** `{tab_ok}/{tab_tot}` (`all_tablets_two_column_folio_spread_verified = {summary.get('all_tablets_two_column_folio_spread_verified')}`)",
        f"- **Devices With All 6 Named Frames:** `{summary.get('devices_all_6_frames_captured')}/{tot}`",
        f"- **Total Screenshots Audited / Healthy:** `{summary.get('total_screenshots_pulled')}` / `{summary.get('total_healthy_frames')}`",
        "",
        "## Device Verification Matrix (`4` Devices x `6` Milestones)",
        "",
        "| Slot | Platform | Form Factor | Device | Status | Named PNGs | Healthy | Day/Night dY | 2-Col Folio | Cloud Egress |",
        "|---|---|---|---|---|---|---|---|---|---|",
    ]
    for rec in summary.get("devices") or []:
        slot_id = str(rec.get("slot_id") or "-")
        plat = str(rec.get("platform") or "").upper()
        ff = str(rec.get("form_factor") or "phone")
        dev = str(rec.get("device_key") or rec.get("resolved_device") or "unknown")
        st = str(rec.get("session_status") or "planned").upper()
        n_named = int(rec.get("named_wave17_frames_count") or 0)
        n_healthy = int(rec.get("healthy_frames_count") or 0)
        dy = rec.get("day_night_luminance_delta")
        dy_str = f"`{dy:.3f}`" if isinstance(dy, (int, float)) else "`-`"
        spread = (
            "YES"
            if rec.get("tablet_two_column_folio_spread_detected")
            else ("N/A (Phone)" if ff == "phone" else "NO")
        )
        eg = "0 B VERIFIED" if rec.get("zero_egress_verified") else "UNVERIFIED"
        lines.append(
            f"| `{slot_id}` | {plat} | {ff} | `{dev}` | **{st}** | `{n_named}/6` | `{n_healthy}/6` | {dy_str} | {spread} | `{eg}` |"
        )

    if verified_receipt and isinstance(verified_receipt.get("component_checks"), list):
        lines.extend(
            [
                "",
                "## Per-Component Visual Verification Matrix (`16` Components)",
                "",
                "| Component ID | Domain | Milestone | Verified | WCAG Contrast | Blank | Clipped | Touch Viols | Egress |",
                "|---|---|---|---|---|---|---|---|---|",
            ]
        )
        for comp in verified_receipt["component_checks"]:
            lines.append(
                f"| `{comp.get('component_id')}` | `{comp.get('domain')}` | `{comp.get('milestone')}` | "
                f"`{comp.get('verified')}` | `{comp.get('wcag_contrast_pass')}` | "
                f"`{comp.get('blank_frame_detected')}` | `{comp.get('clipped_elements_count')}` | "
                f"`{comp.get('touch_target_violations_count')}` | `{comp.get('egress_bytes')} B` |"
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
    return "\n".join(lines)


# ---------------------------------------------------------------------------
# Shared Device Audit Pipeline (used by both `--audit-dir` and Live Execution)
# ---------------------------------------------------------------------------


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
    min_day_night_delta: float = MIN_DAY_NIGHT_LUMA_DELTA,
    min_status_bar_contrast: float = MIN_STATUS_BAR_CONTRAST,
) -> Tuple[Dict[str, Any], Optional[Dict[str, Any]]]:
    plat = str(slot.get("platform") or "android").lower()
    is_tablet_slot = str(slot.get("form_factor") or "").lower() == "tablet"
    parsed = parse_wave17_logs(log_texts, require_tablet_folio_spread=is_tablet_slot)

    # Order shots cleanly by EXPECTED_WAVE17_MILESTONES first, then any extras
    shot_by_stem = {p.stem.lower(): p for p in pulled_shots if p.is_file()}
    ordered_shots: List[pathlib.Path] = []
    seen_paths: Set[pathlib.Path] = set()
    for ms_name in EXPECTED_WAVE17_MILESTONES:
        p = shot_by_stem.get(ms_name.lower())
        if p is not None and p not in seen_paths:
            ordered_shots.append(p)
            seen_paths.add(p)
    for p in sorted(pulled_shots):
        if p.is_file() and p not in seen_paths:
            ordered_shots.append(p)
            seen_paths.add(p)

    crop_pb = plat == "android"
    audits = [
        analyze_wave17_frame(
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

    trans_eval = evaluate_day_night_and_transitions(
        audits,
        crop_pillarbox=crop_pb,
        min_day_night_delta=min_day_night_delta,
        require_day_night_delta=True,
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
                if t1_f - t0_f >= 8.0:
                    tc_start_sec = t0_f + 3.5
                else:
                    tc_start_sec = t0_f
                if max_ms_elapsed > 0.0:
                    tc_end_sec = min(t1_f, t0_f + max_ms_elapsed + 1.5)
                else:
                    tc_end_sec = t1_f
                break
        video_manifest = inspect_video_frame_by_frame(
            mp4_path,
            sample_fps=sample_fps,
            max_frames=max_frames,
            frames_dir=frames_dir,
            crop_pillarbox=crop_pb,
            min_day_night_delta=min_day_night_delta,
            min_status_bar_contrast=min_status_bar_contrast,
            require_day_night_delta=True,
            start_sec=tc_start_sec,
            end_sec=tc_end_sec,
        )

    expected_set = {m.lower() for m in EXPECTED_WAVE17_MILESTONES}
    named_count = sum(1 for p in ordered_shots if p.stem.lower() in expected_set)

    violations = list(parsed["violations"])
    if named_count < len(EXPECTED_WAVE17_MILESTONES):
        violations.append(
            f"captured_named_frames={named_count}_expected_{len(EXPECTED_WAVE17_MILESTONES)}"
        )
    for a in audits:
        if a.get("blank_frame_detected"):
            violations.append(f"blank_milestone_frame:{a.get('name')}")
        if not a.get("status_bar_contrast_ok"):
            violations.append(
                f"low_status_bar_contrast:{a.get('name')}={a.get('status_bar_contrast')}"
            )
    if not trans_eval["day_night_delta_pass"]:
        violations.append(
            f"day_night_luminance_delta={trans_eval['day_night_luminance_delta']}_below_{min_day_night_delta}"
        )
    if trans_eval["frozen_ui_detected"]:
        violations.append(
            f"frozen_ui_milestone_transitions:{','.join(trans_eval['zero_change_transitions']) or 'identical'}"
        )
    if video_manifest is not None:
        for vv in video_manifest.get("violations") or []:
            violations.append(f"video:{vv}")

    sess_status = initial_status
    if (
        not parsed["zero_egress_verified"]
        or not parsed["all_wave17_assertions_verified"]
        or violations
    ):
        sess_status = "failed"

    frozen_any = bool(
        trans_eval["frozen_ui_detected"]
        or (video_manifest and video_manifest.get("frozen_ui_detected"))
    )
    dn_pass_all = bool(
        trans_eval["day_night_delta_pass"]
        and (video_manifest is None or video_manifest.get("day_night_delta_pass") is True)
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
        "all_wave17_assertions_verified": parsed["all_wave17_assertions_verified"],
        "all_16_components_checked": parsed["all_16_components_checked"],
        "tablet_two_column_folio_spread_detected": parsed[
            "tablet_two_column_folio_spread_detected"
        ],
        "ambient_egress_bytes": parsed["ambient_egress_bytes"],
        "named_wave17_frames_count": named_count,
        "healthy_frames_count": healthy_count,
        "day_night_luminance_delta": trans_eval["day_night_luminance_delta"],
        "day_night_delta_pass": dn_pass_all,
        "frozen_ui_detected": frozen_any,
        "zero_change_transitions": trans_eval["zero_change_transitions"],
        "component_checks": parsed["component_checks"],
        "receipts": parsed["receipts"],
        "violations": violations,
        "screenshot_paths": [str(p) for p in ordered_shots],
        "screenshot_audits": audits,
        "video_inspection": (
            {
                k: v
                for k, v in video_manifest.items()
                if k != "frames"
            }
            if video_manifest is not None
            else None
        ),
    }
    return rec_entry, video_manifest


# ---------------------------------------------------------------------------
# Offline `--audit-dir` & `--inspect-video` Runner
# ---------------------------------------------------------------------------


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
    for s in WAVE17_SLOTS:
        if s.slot_id.lower() == low or wave9.slugify(s.preferred) in low:
            return {
                "slot_id": s.slot_id,
                "platform": s.platform,
                "form_factor": s.form_factor,
                "device_group": s.device_group,
                "device_key": s.preferred,
                "role": s.role,
            }

    plat = "ios" if (low.startswith("ios") or "iphone" in low or "ipad" in low) else "android"
    ff = "tablet" if any(tok in low for tok in ("ipad", "tab", "tablet", "folio")) else "phone"
    return {
        "slot_id": dpath.name,
        "platform": plat,
        "form_factor": ff,
        "device_group": "audit_local",
        "device_key": dpath.name,
        "role": f"Offline audit {plat} {ff}",
    }


def _collect_audit_dir_logs(dpath: pathlib.Path) -> List[str]:
    texts: List[str] = []
    for lp in sorted(dpath.glob("*.log")):
        if lp.is_file():
            texts.append(lp.read_text(encoding="utf-8", errors="replace"))
    for txt_p in sorted(dpath.glob("*.txt")):
        if txt_p.is_file():
            texts.append(txt_p.read_text(encoding="utf-8", errors="replace"))
    if not any(RECEIPT_MARKER in t for t in texts):
        for jp in (dpath / "receipt.json", dpath / "wave17_receipt.json"):
            if jp.is_file():
                raw = jp.read_text(encoding="utf-8", errors="replace").strip()
                if raw.startswith("{"):
                    texts.append(f"{RECEIPT_MARKER}{raw}")
    return texts


def run_audit_dir_mode(
    audit_dir: pathlib.Path,
    output_dir: pathlib.Path,
    *,
    inspect_video: Optional[pathlib.Path] = None,
    sample_fps: float = 1.0,
    max_frames: int = 60,
    min_day_night_delta: float = MIN_DAY_NIGHT_LUMA_DELTA,
    min_status_bar_contrast: float = MIN_STATUS_BAR_CONTRAST,
) -> Tuple[Dict[str, Any], Dict[str, Any], Optional[Dict[str, Any]]]:
    """Run deterministic offline PNG/log/video frame-by-frame audit on `audit_dir`."""
    if not audit_dir.is_dir():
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

    for dpath in device_dirs:
        slot = _infer_slot_for_audit_dir(dpath)
        shots_sub = dpath / "screenshots"
        if shots_sub.is_dir():
            pngs = [
                p
                for p in sorted(shots_sub.glob("*.png"))
                if p.is_file() and p.name != MASTER_BOARD_FILENAME
            ]
        else:
            pngs = [
                p
                for p in sorted(dpath.glob("*.png"))
                if p.is_file() and p.name != MASTER_BOARD_FILENAME
            ]

        logs = _collect_audit_dir_logs(dpath)
        mp4_candidates = sorted(p for p in dpath.glob("*.mp4") if p.is_file())
        dev_mp4: Optional[pathlib.Path] = mp4_candidates[0] if mp4_candidates else None
        if dev_mp4 is None and len(device_dirs) == 1 and inspect_video is not None:
            dev_mp4 = inspect_video

        dev_frames_dir = output_dir / wave9.slugify(str(slot["slot_id"])) / "video_frames"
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
            min_day_night_delta=min_day_night_delta,
            min_status_bar_contrast=min_status_bar_contrast,
        )
        records.append(rec)
        if v_man is not None:
            v_man_copy = dict(v_man)
            v_man_copy["slot_id"] = slot["slot_id"]
            v_man_copy["device_key"] = slot["device_key"]
            video_manifests.append(v_man_copy)

    extra_violations: List[str] = []
    if inspect_video is not None and not any(
        pathlib.Path(vm.get("video_path") or "") == inspect_video for vm in video_manifests
    ):
        cli_vm = inspect_video_frame_by_frame(
            inspect_video,
            sample_fps=sample_fps,
            max_frames=max_frames,
            frames_dir=output_dir / "cli_video_frames",
            crop_pillarbox=True,
            min_day_night_delta=min_day_night_delta,
            min_status_bar_contrast=min_status_bar_contrast,
            require_day_night_delta=True,
        )
        video_manifests.append(cli_vm)
        for vv in cli_vm.get("violations") or []:
            extra_violations.append(f"cli_video:{vv}")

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
                "day_night_delta_pass": all(
                    vm.get("day_night_delta_pass") for vm in video_manifests
                ),
                "videos": video_manifests,
            }
        )
        (output_dir / FRAME_MANIFEST_FILENAME).write_text(
            json.dumps(combined_manifest, indent=2) + "\n",
            encoding="utf-8",
        )

    board_meta = render_wave17_master_contact_sheet(
        records,
        output_dir / MASTER_BOARD_FILENAME,
        mode="audit",
    )
    verified_receipt = build_verified_components_receipt(
        records,
        mode="audit",
        extra_violations=extra_violations,
    )
    (output_dir / VERIFIED_COMPONENTS_RECEIPT_FILENAME).write_text(
        json.dumps(verified_receipt, indent=2) + "\n",
        encoding="utf-8",
    )
    summary = build_wave17_summary(
        mode="audit",
        batch_size=MAX_CONCURRENT_SESSIONS,
        resolved_slots=[],
        builds=[],
        records=records,
        catalog_source=f"offline_audit_dir:{audit_dir}",
        master_board_meta=board_meta,
        verified_receipt=verified_receipt,
    )
    (output_dir / "summary.json").write_text(
        json.dumps(summary, indent=2) + "\n",
        encoding="utf-8",
    )
    (output_dir / "report.md").write_text(
        render_wave17_report_markdown(summary, verified_receipt) + "\n",
        encoding="utf-8",
    )
    return summary, verified_receipt, combined_manifest


# ---------------------------------------------------------------------------
# Live BrowserStack Execution (`--execute-android` / `--execute-ios` / `--live`)
# ---------------------------------------------------------------------------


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
    batches = plan_wave17_batches(resolved_slots, plat, batch_size=batch_size)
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

    for b_idx, batch_slots in enumerate(batches, 1):
        devs = [str(s["resolved_device"]) for s in batch_slots]
        print(f"[launch] {plat} batch {b_idx}/{len(batches)}: {devs}", flush=True)
        cur_net: Optional[str] = (
            None
            if (omit_network_profile or any("ipad" in d.lower() for d in devs))
            else "airplane-mode"
        )
        fallbacks: List[str] = []
        build_id: Optional[str] = None
        used_payload: Dict[str, Any] = {}

        for _ in range(4):
            payload = build_wave17_payload(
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
            clean_err = sanitized_body.replace("\n", " ")[:180]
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
            raise RuntimeError(f"Failed to start BrowserStack {plat} Wave 17 build for {devs}")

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
                sanitized_detail = wave12.sanitize_text(json.dumps(detail, indent=2), user, key)
                (dev_dir / "session_detail.json").write_text(
                    sanitized_detail + "\n",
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
            prelim_parsed = parse_wave17_logs(log_texts, require_tablet_folio_spread=False)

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
            for idx_s, su in enumerate(direct_urls, 1):
                out_p = shots_dir / f"bs_direct_{idx_s:02d}.png"
                if wave9._download_asset(su, out_p, user, key):
                    pulled_shots.append(out_p)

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
                    recs_m = list(prelim_parsed.get("receipts") or [])
                    if any(r.get("milestones") for r in recs_m):
                        pulled_shots.extend(
                            extract_wave17_named_frames(
                                mp4_path,
                                tcs,
                                recs_m,
                                shots_dir,
                                dur,
                                crop_pillarbox=(plat == "android"),
                            )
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
            )
            if v_manifest is not None:
                v_copy = dict(v_manifest)
                v_copy["slot_id"] = slot.get("slot_id")
                v_copy["device_key"] = dkey
                (dev_dir / FRAME_MANIFEST_FILENAME).write_text(
                    wave12.sanitize_text(json.dumps(v_copy, indent=2), user, key) + "\n",
                    encoding="utf-8",
                )
                video_manifests.append(v_copy)

            sanitized_rec = wave12.sanitize_text(json.dumps(rec_entry, indent=2), user, key)
            (dev_dir / "parsed_receipt.json").write_text(
                sanitized_rec + "\n",
                encoding="utf-8",
            )
            records.append(rec_entry)

    return builds, records, video_manifests


# ---------------------------------------------------------------------------
# CLI Entrypoint
# ---------------------------------------------------------------------------


def parse_args(argv: Optional[Sequence[str]] = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dry-run", action="store_true")
    parser.add_argument(
        "--allow-unverified",
        action="store_true",
        help="Allow offline placeholder device resolution when live BrowserStack catalog is unavailable.",
    )
    parser.add_argument(
        "--resolve-live-catalog",
        action="store_true",
        help="In --dry-run mode, query the live BrowserStack devices catalog.",
    )
    parser.add_argument("--catalog-file", type=pathlib.Path, default=None)
    parser.add_argument(
        "--audit-dir",
        type=pathlib.Path,
        default=None,
        help="Run deterministic offline PNG/log/frame-by-frame audit over a local directory.",
    )
    parser.add_argument(
        "--inspect-video",
        type=pathlib.Path,
        default=None,
        help="Inspect an MP4 video frame-by-frame via ffprobe+ffmpeg and emit frame_by_frame_manifest.json.",
    )
    parser.add_argument("--sample-fps", type=float, default=1.0)
    parser.add_argument("--max-frames", type=int, default=60)
    parser.add_argument(
        "--live",
        action="store_true",
        help="Execute live BrowserStack verification across all 4 physical devices.",
    )
    parser.add_argument("--execute-android", action="store_true")
    parser.add_argument("--execute-ios", action="store_true")
    parser.add_argument("--execute-all", action="store_true")
    parser.add_argument("--preserve-passing", action="store_true")
    parser.add_argument("--slots", type=str, default="")
    parser.add_argument(
        "--exclude-devices",
        type=str,
        default="",
        help="Comma-separated BrowserStack device keys to exclude (triggers slot fallbacks).",
    )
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
    parser.add_argument("--output-dir", type=pathlib.Path, default=DEFAULT_OUTPUT_DIR)
    parser.add_argument("--mcp-config", type=pathlib.Path, default=None)
    return parser.parse_args(argv)


def main(argv: Optional[Sequence[str]] = None) -> int:
    args = parse_args(argv)
    batch_size = clamp_batch_size(args.batch_size)
    args.output_dir.mkdir(parents=True, exist_ok=True)

    # 1. Offline Directory + Video Audit Mode
    if args.audit_dir is not None:
        summary, verified_receipt, _ = run_audit_dir_mode(
            args.audit_dir,
            args.output_dir,
            inspect_video=args.inspect_video,
            sample_fps=args.sample_fps,
            max_frames=args.max_frames,
        )
        print(
            f"[audit] trust_state={summary['trust_state']} "
            f"devices={summary['devices_passing']}/{summary['devices_total']} "
            f"components={verified_receipt['verified_components_count']}/16",
            flush=True,
        )
        return 0 if summary["trust_state"] == "local_audit_verified" else 1

    # 2. Standalone Video Frame-by-Frame Inspection Mode
    if args.inspect_video is not None and not (
        args.dry_run or args.live or args.execute_all or args.execute_android or args.execute_ios
    ):
        manifest = inspect_video_frame_by_frame(
            args.inspect_video,
            sample_fps=args.sample_fps,
            max_frames=args.max_frames,
            frames_dir=args.output_dir / "video_frames",
        )
        (args.output_dir / FRAME_MANIFEST_FILENAME).write_text(
            json.dumps(manifest, indent=2) + "\n",
            encoding="utf-8",
        )
        print(
            f"[video] frames={manifest['frames_extracted_count']} "
            f"healthy={manifest['all_frames_healthy']} "
            f"day_night_dY={manifest['day_night_luminance_delta']} "
            f"frozen={manifest['frozen_ui_detected']}",
            flush=True,
        )
        return 0 if manifest["all_frames_healthy"] else 1

    run_all = bool(args.live or args.execute_all)
    run_android = bool(args.execute_android or run_all)
    run_ios = bool(args.execute_ios or run_all)
    slot_filter = {s.strip() for s in str(args.slots or "").split(",") if s.strip()}

    # 3. Dry-Run Planning Mode
    if args.dry_run or not (run_android or run_ios):
        selected_dry = [
            s for s in WAVE17_SLOTS if not slot_filter or s.slot_id in slot_filter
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

        resolved_dry = resolve_wave17_slots(
            selected_dry,
            catalog_dry,
            allow_unverified=True if catalog_dry is None else bool(args.allow_unverified),
        )
        batch_plan = {
            "android_batches": [
                [str(s.get("resolved_device")) for s in b]
                for b in plan_wave17_batches(resolved_dry, "android", batch_size=batch_size)
            ],
            "ios_batches": [
                [str(s.get("resolved_device")) for s in b]
                for b in plan_wave17_batches(resolved_dry, "ios", batch_size=batch_size)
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
                "tablet_two_column_folio_spread_detected": False,
                "named_wave17_frames_count": 0,
                "healthy_frames_count": 0,
                "screenshot_paths": [],
            }
            for r in resolved_dry
        ]
        board_meta = render_wave17_master_contact_sheet(
            dry_records,
            args.output_dir / MASTER_BOARD_FILENAME,
            mode="dry_run",
        )
        verified_receipt = build_verified_components_receipt(dry_records, mode="dry_run")
        (args.output_dir / VERIFIED_COMPONENTS_RECEIPT_FILENAME).write_text(
            json.dumps(verified_receipt, indent=2) + "\n",
            encoding="utf-8",
        )
        summary = build_wave17_summary(
            mode="dry_run",
            batch_size=batch_size,
            resolved_slots=resolved_dry,
            builds=[],
            records=dry_records,
            catalog_source=catalog_source,
            master_board_meta=board_meta,
            verified_receipt=verified_receipt,
            batch_plan=batch_plan,
        )
        (args.output_dir / "summary.json").write_text(
            json.dumps(summary, indent=2) + "\n",
            encoding="utf-8",
        )
        (args.output_dir / "report.md").write_text(
            render_wave17_report_markdown(summary, verified_receipt) + "\n",
            encoding="utf-8",
        )
        return 0

    # 4. Live BrowserStack Execution Mode
    cfg_paths = (args.mcp_config,) if args.mcp_config else tour.DEFAULT_MCP_CONFIG_PATHS
    user, key = wave12.load_browserstack_credentials(cfg_paths, allow_mcp_fallback=True)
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
            existing_builds = list(prev.get("builds") or [])
            for res_row in prev.get("device_resolution") or []:
                if isinstance(res_row, dict) and res_row.get("slot_id"):
                    existing_resolutions[str(res_row["slot_id"])] = res_row
            for rec in prev.get("devices") or []:
                is_tab = str(rec.get("form_factor") or "").lower() == "tablet"
                tab_ok = (not is_tab) or (
                    rec.get("tablet_two_column_folio_spread_detected") is True
                )
                if (
                    isinstance(rec, dict)
                    and rec.get("slot_id")
                    and rec.get("session_status") == "passed"
                    and rec.get("zero_egress_verified") is True
                    and rec.get("all_wave17_assertions_verified") is True
                    and rec.get("all_16_components_checked") is True
                    and tab_ok
                    and int(rec.get("named_wave17_frames_count") or 0)
                    == len(EXPECTED_WAVE17_MILESTONES)
                ):
                    existing_records[str(rec["slot_id"])] = rec
        except (OSError, ValueError):
            pass

    selected = [
        s
        for s in WAVE17_SLOTS
        if ((s.platform == "android" and run_android) or (s.platform == "ios" and run_ios))
        and (not slot_filter or s.slot_id in slot_filter)
        and s.slot_id not in existing_records
    ]
    resolved = (
        resolve_wave17_slots(selected, catalog, allow_unverified=False) if selected else []
    )

    new_builds: List[Dict[str, Any]] = []
    new_records: List[Dict[str, Any]] = []
    video_manifests: List[Dict[str, Any]] = []
    for slot_id, prec in existing_records.items():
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
        merged_by_slot[s.slot_id] for s in WAVE17_SLOTS if s.slot_id in merged_by_slot
    ]

    merged_res_by_slot = dict(existing_resolutions)
    for res_row in resolved:
        merged_res_by_slot[str(res_row["slot_id"])] = dict(res_row)
    ordered_res = [
        merged_res_by_slot[s.slot_id]
        for s in WAVE17_SLOTS
        if s.slot_id in merged_res_by_slot
    ]

    if video_manifests:
        top_vm = {
            "schema_version": SCHEMA_VERSION,
            "timestamp_utc": dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
            "videos_count": len(video_manifests),
            "all_frames_healthy": all(vm.get("all_frames_healthy") for vm in video_manifests),
            "frozen_ui_detected": any(vm.get("frozen_ui_detected") for vm in video_manifests),
            "day_night_delta_pass": all(vm.get("day_night_delta_pass") for vm in video_manifests),
            "videos": video_manifests,
        }
        (args.output_dir / FRAME_MANIFEST_FILENAME).write_text(
            wave12.sanitize_text(json.dumps(top_vm, indent=2), user, key) + "\n",
            encoding="utf-8",
        )

    board_meta = render_wave17_master_contact_sheet(
        ordered_recs,
        args.output_dir / MASTER_BOARD_FILENAME,
        mode="live",
    )
    verified_receipt = build_verified_components_receipt(ordered_recs, mode="live")
    (args.output_dir / VERIFIED_COMPONENTS_RECEIPT_FILENAME).write_text(
        wave12.sanitize_text(json.dumps(verified_receipt, indent=2), user, key) + "\n",
        encoding="utf-8",
    )
    summary = build_wave17_summary(
        mode="live",
        batch_size=batch_size,
        resolved_slots=ordered_res,
        builds=existing_builds + new_builds,
        records=ordered_recs,
        catalog_source=catalog_source,
        master_board_meta=board_meta,
        verified_receipt=verified_receipt,
    )
    sanitized_summary = wave12.sanitize_text(json.dumps(summary, indent=2), user, key)
    (args.output_dir / "summary.json").write_text(
        sanitized_summary + "\n",
        encoding="utf-8",
    )
    sanitized_report = wave12.sanitize_text(
        render_wave17_report_markdown(summary, verified_receipt), user, key
    )
    (args.output_dir / "report.md").write_text(
        sanitized_report + "\n",
        encoding="utf-8",
    )

    passing = summary["devices_passing"]
    tot = summary["devices_total"]
    zero_eg = summary["devices_zero_egress_verified"]
    frames = summary["total_screenshots_pulled"]
    trust = summary["trust_state"]
    print(
        f"[complete] trust_state={trust} {passing}/{tot} PASS | frames={frames} | "
        f"components={verified_receipt['verified_components_count']}/16 | 0 B egress {zero_eg}/{tot}",
        flush=True,
    )
    return 0 if trust == "live_real_device_verified" else 1


if __name__ == "__main__":
    raise SystemExit(main())
