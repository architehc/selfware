#!/usr/bin/env python3
"""BrowserStack Wave 14 Live Real-Device Verification & Visual Screenshot Runner:
Playable Swipe-Arcade, Top-Charts Widgets, Innovative UIs & Local 6-Model Mix.

Executes across 6 diverse physical BrowserStack real devices (`3` Android + `3` iOS/iPadOS,
`MAX_CONCURRENT_SESSIONS = 2` so queue limits are never exceeded) and captures 10 named
crisp real-device screenshots per device (`60` real-device PNGs total) with strict `0 B`
cloud egress verification:
  - Android (`Wave14SwipeArcadeAndTopChartsInstrumentedTest`):
      1. `android_pixel9_pro_flagship`: `Google Pixel 9 Pro-15.0`
      2. `android_s24_ultra_oneui`: `Samsung Galaxy S24 Ultra-14.0` (or `Samsung Galaxy S23-13.0`)
      3. `android_tab_a9_plus_folio`: `Samsung Galaxy Tab A9 Plus-14.0` (`>= 600dp` 2-col Folio)
  - iOS / iPadOS (`Wave14SwipeArcadeAndTopChartsRealDeviceUITests`):
      4. `ios_iphone16_pro_dynamic_island`: `iPhone 16 Pro-18` (or `iPhone 16-18`)
      5. `ios_iphone16e_375pt_hig`: `iPhone 16e-18` (or `iPhone 15-17` — `375pt` HIG `>= 44pt`)
      6. `ipados_air13_folio_page`: `iPad Air 13 2025-18` (`13"` `1024x1366pt` `.presentationSizing(.page)`)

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

import run_browserstack_invisible_forces_and_coach as ifc  # noqa: E402
import run_browserstack_realworld_conditions as rw  # noqa: E402
import run_browserstack_substrate_deep_visual_tour as tour  # noqa: E402
import run_browserstack_wave9_visual_craft as wave9  # noqa: E402
import run_browserstack_wave12_frontier_shield_and_care as wave12  # noqa: E402

SCHEMA_VERSION = "selfware-bs-wave14-swipe-arcade-top-charts-and-6model-mix/1.0"
SUITE_NAME = "browserstack_wave14_swipe_arcade_and_top_charts"
RECEIPT_MARKER = "SELFWARE_WAVE14_RECEIPT:"
MAX_CONCURRENT_SESSIONS = 2

DEFAULT_ANDROID_APK = wave12.DEFAULT_ANDROID_APK
DEFAULT_ANDROID_TEST_APK = wave12.DEFAULT_ANDROID_TEST_APK
DEFAULT_IOS_IPA = pathlib.Path("/tmp/sw-wave14-ios-pkg/SelfwareSubstrate-ios-arm64.ipa")
DEFAULT_IOS_RUNNER_ZIP = pathlib.Path(
    "/tmp/sw-wave14-ios-pkg/SelfwareSubstrateRealDeviceUITests-Runner.zip"
)
DEFAULT_OUTPUT_DIR = pathlib.Path(
    "/Users/ivo/.gemini/antigravity-cli/brain/90e50ec0-cd2a-463e-95e5-3560cbc1c639/"
    "browserstack_wave14_swipe_arcade_and_top_charts"
)

ANDROID_TEST_CLASSES: Tuple[str, ...] = (
    "design.selfware.substrate.Wave14SwipeArcadeAndTopChartsInstrumentedTest",
)
IOS_ONLY_TESTING: Tuple[str, ...] = (
    "SelfwareSubstrateRealDeviceUITests/Wave14SwipeArcadeAndTopChartsRealDeviceUITests",
)

EXPECTED_WAVE14_MILESTONES: Tuple[str, ...] = (
    "01_fox_lane_dodge_day_gameplay",
    "02_fox_lane_dodge_nocturne_night",
    "03_vellum_2048_swipe_press",
    "04_inbox_zero_4way_triage_ai_draft",
    "05_swipe_arcade_8app_model_mix_catalog",
    "06_top_charts_widgy_mononote_streaks_day",
    "07_top_charts_drafts_things3_magic_plus_fantastical",
    "08_top_charts_onesec_breathing_camscanner_pq_pdf_night",
    "09_top_charts_16app_platform_leaders_matrix",
    "10_enablement_local_6model_mix_and_lora_soup_verified",
)

REQUIRED_WAVE14_ASSERTIONS: Tuple[str, ...] = (
    "fox_lane_dodge_day_and_night_verified",
    "vellum_2048_press_verified",
    "inbox_zero_qwen35_draft_verified",
    "swipe_arcade_8app_catalog_verified",
    "top_charts_widgy_mononote_streaks_shortcuts_verified",
    "top_charts_things3_magic_plus_and_fantastical_verified",
    "top_charts_onesec_and_camscanner_pq_pdf_night_verified",
    "top_charts_16app_leaders_matrix_verified",
    "enablement_local_6model_mix_and_16lora_soup_verified",
)

WAVE14_SLOTS: Tuple[tour.TourDeviceSlot, ...] = (
    tour.TourDeviceSlot(
        slot_id="android_pixel9_pro_flagship",
        platform="android",
        device_group="dg7_android_flagship_vulkan",
        role="Google Pixel 9 Pro Android 15 OLED Flagship — Swipe-Arcade, Top-Charts & 6-Model Mix",
        form_factor="phone",
        preferred="Google Pixel 9 Pro-15.0",
        fallbacks=("Google Pixel 9-15.0", "Google Pixel 8 Pro-14.0", "Google Pixel 8-14.0"),
        min_os_major=13,
    ),
    tour.TourDeviceSlot(
        slot_id="android_s24_ultra_oneui",
        platform="android",
        device_group="dg7_android_flagship_vulkan",
        role="Samsung Galaxy S24 Ultra Android 14 One UI — Swipe-Arcade, Top-Charts & 6-Model Mix",
        form_factor="phone",
        preferred="Samsung Galaxy S24 Ultra-14.0",
        fallbacks=("Samsung Galaxy S23-13.0", "Samsung Galaxy S23 Ultra-13.0", "Samsung Galaxy S22-12.0"),
        min_os_major=12,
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
        role="iPhone 16 Pro iOS 18 Dynamic Island OLED — Swipe-Arcade, Top-Charts & 6-Model Mix",
        form_factor="phone",
        preferred="iPhone 16 Pro-18",
        fallbacks=("iPhone 16-18", "iPhone 15 Pro-17"),
        min_os_major=16,
    ),
    tour.TourDeviceSlot(
        slot_id="ios_iphone16e_375pt_hig",
        platform="ios",
        device_group="dg2_ios_mid_iphone",
        role="Compact 375pt iPhone 16e iOS 18 — HIG >=44pt Floor, Swipe-Arcade, Top-Charts & 6-Model Mix",
        form_factor="phone",
        preferred="iPhone 16e-18",
        fallbacks=("iPhone 15-17", "iPhone 14-16"),
        min_os_major=16,
    ),
    tour.TourDeviceSlot(
        slot_id="ipados_air13_folio_page",
        platform="ios",
        device_group="dg4_ios_pro_tablet_m5",
        role="13in iPad Air 13 2025 iPadOS 18 — 1024x1366pt 2-Column Folio Spread & .presentationSizing(.page)",
        form_factor="tablet",
        preferred="iPad Air 13 2025-18",
        fallbacks=("iPad Air 6-17", "iPad Pro 13 2024-18", "iPad Air 13 2024-17", "iPad Pro 13 2025-26"),
        min_os_major=16,
    ),
)


def clamp_batch_size(batch_size: int) -> int:
    """Strictly enforce BrowserStack concurrency safety (`1 <= batch_size <= 2`)."""
    return max(1, min(MAX_CONCURRENT_SESSIONS, int(batch_size)))


def resolve_wave14_slots(
    slots: Sequence[tour.TourDeviceSlot],
    catalog: Optional[Sequence[wave9.CatalogDevice]],
    *,
    allow_unverified: bool = False,
) -> List[Dict[str, Any]]:
    """Resolve Wave 14 target device slots against BrowserStack's live catalog."""
    return tour.resolve_device_slots(slots, catalog, allow_unverified=allow_unverified)


def plan_wave14_batches(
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


def build_wave14_payload(
    *,
    platform: str,
    devices: Sequence[str],
    app_url: str,
    test_suite_url: str,
    network_profile: Optional[str] = "airplane-mode",
    batch_index: int = 1,
) -> Dict[str, Any]:
    """Construct BrowserStack Espresso v2 or XCUITest v2 payload for Wave 14."""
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
        "SELFWARE_QA_PROFILE": "wave14_swipe_arcade_and_top_charts",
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
        "project": f"Selfware-v0.9.17-Wave14SwipeArcadeTopCharts-{plat.upper()}",
        "buildTag": f"wave14-swipe-arcade-top-charts-{plat}-b{batch_index}",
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
    """Match a Wave 14 receipt strictly to its corresponding BrowserStack testcase."""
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
    keyword_map = (
        ("swipe_arcade", ("test01", "swipearcade")),
        ("top_charts", ("test02", "topcharts")),
        ("enablement", ("test03", "endpointenablement", "sixmodelmix")),
    )
    for suite_key, needles in keyword_map:
        if suite_key in suite_raw:
            for tc in tcs:
                cand = str(tc.get("name") or tc.get("test") or "").strip().lower()
                if any(n in cand for n in needles):
                    return tc

    return tcs[idx] if 0 <= idx < len(tcs) else tcs[-1]


def extract_wave14_named_frames(
    mp4_path: pathlib.Path,
    tcs: Sequence[Mapping[str, Any]],
    receipts: Sequence[Mapping[str, Any]],
    shots_dir: pathlib.Path,
    dur: float,
    *,
    crop_pillarbox: bool = True,
) -> List[pathlib.Path]:
    """Extract and pillarbox-crop all 10 named Wave 14 PNGs aligned by testcase & luminance."""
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
            with tempfile.TemporaryDirectory(prefix="sw_w14_align_") as td:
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

            with tempfile.TemporaryDirectory(prefix="sw_w14_pick_") as pick_td:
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
                        cand_score = abs(my - target_mean) + 0.85 * abs(sy - target_std) + 0.04 * abs(off)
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


def parse_wave14_logs(log_texts: Sequence[str]) -> Dict[str, Any]:
    """Parse `SELFWARE_WAVE14_RECEIPT:` JSON lines and `TrafficStats UID TX delta` egress proofs."""
    combined = "\n".join(t for t in log_texts if t)
    raw_receipts = wave9.extract_balanced_json_after(combined, RECEIPT_MARKER)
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

    flag_states: Dict[str, bool] = {flag: False for flag in REQUIRED_WAVE14_ASSERTIONS}
    logged_milestones: List[str] = []
    logged_set: Set[str] = set()
    tablet_spread = False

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

        cmaps: List[Mapping[str, Any]] = [r]
        assertions_map = r.get("assertions")
        if isinstance(assertions_map, Mapping):
            cmaps.append(assertions_map)

        for flag in REQUIRED_WAVE14_ASSERTIONS:
            for cmap in cmaps:
                if flag in cmap:
                    if cmap.get(flag) is True:
                        flag_states[flag] = True
                    elif cmap.get(flag) is False:
                        violations.append(f"{flag}=false")

        for ms in r.get("milestones") or []:
            if isinstance(ms, dict) and ms.get("name"):
                nm = wave9.slugify(str(ms["name"]))
                if nm not in logged_set:
                    logged_set.add(nm)
                    logged_milestones.append(nm)

    if dedup_receipts:
        for flag, ok in flag_states.items():
            if not ok and f"{flag}=false" not in violations:
                violations.append(f"missing_required_flag:{flag}")
        for expected_ms in EXPECTED_WAVE14_MILESTONES:
            if expected_ms not in logged_set:
                violations.append(f"missing_milestone:{expected_ms}")

    has_proof = bool(dedup_receipts) and (
        bool(egress_vals)
        or all(r.get("zero_egress_verified") is True for r in dedup_receipts)
    )
    ambient_egress = max(egress_vals) if egress_vals else (0 if has_proof else None)
    zero_ok = bool(has_proof and ambient_egress == 0 and not violations)
    all_assertions_ok = bool(dedup_receipts) and all(flag_states.values()) and not violations
    all_10_logged = all(m in logged_set for m in EXPECTED_WAVE14_MILESTONES)

    out: Dict[str, Any] = {
        "receipts": dedup_receipts,
        "receipts_count": len(dedup_receipts),
        "traffic_stats_deltas": traffic_deltas,
        "ambient_egress_bytes": ambient_egress,
        "zero_egress_verified": zero_ok,
        "all_wave14_assertions_verified": all_assertions_ok,
        "milestone_names": logged_milestones,
        "all_10_milestones_logged": all_10_logged,
        "tablet_two_column_folio_spread_detected": tablet_spread,
        "violations": violations,
    }
    out.update(flag_states)
    return out


def render_wave14_master_board(
    device_records: Sequence[Mapping[str, Any]],
    output_path: pathlib.Path,
    *,
    mode: str = "live",
    timestamp_utc: Optional[str] = None,
) -> Dict[str, Any]:
    """Compose pure-Python stdlib PNG master board showing 6 physical devices x 10 named frames."""
    ts = timestamp_utc or dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%d %H:%M UTC")
    cols_per_device = len(EXPECTED_WAVE14_MILESTONES)
    tile_w, tile_h = 184, 308
    pad_x, pad_y = 12, 16
    row_header_h = 44
    row_h = row_header_h + tile_h + 38
    margin_x = 24
    header_h = 112
    width = margin_x * 2 + cols_per_device * tile_w + (cols_per_device - 1) * pad_x
    rows = max(1, len(device_records))
    height = header_h + rows * (row_h + pad_y) + 46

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
    c.fill_rect(margin_x, 18, width - margin_x, 96, panel)
    c.stroke_rect(margin_x, 18, width - margin_x, 96, border, t=1)
    c.draw_text(
        margin_x + 18,
        30,
        "SELFWARE WAVE 14 REAL-DEVICE BOARD: SWIPE-ARCADE, TOP-CHARTS & 6-MODEL MIX (60 FRAMES)",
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
        f"FRAMES: {total_shots} | 0 B CLOUD EGRESS: {zero_cnt}/{len(device_records)} | {ts}"
    )
    all_green = bool(
        device_records and pass_cnt == len(device_records) and zero_cnt == len(device_records)
    )
    c.draw_text(
        margin_x + 18,
        62,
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
            f"{st} | {len(shots)}/10 PNGS | {eg_txt}",
            st_col,
            scale=2,
            max_px=404,
        )

        by_stem = {sp.stem.lower(): sp for sp in shots}
        for col_idx, expected_name in enumerate(EXPECTED_WAVE14_MILESTONES):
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
                    c.draw_text(tx + 10, ty + tile_h // 2, "DECODE ERR", rose, scale=1, max_px=tile_w - 20)
            else:
                placeholder = "PLANNED" if mode != "live" else "MISSING"
                c.draw_text(
                    tx + 22,
                    ty + tile_h // 2,
                    placeholder,
                    muted if mode != "live" else rose,
                    scale=2,
                    max_px=tile_w - 36,
                )
            c.draw_text(
                tx + 4,
                ty + tile_h + 10,
                expected_name,
                muted,
                scale=1,
                max_px=tile_w - 8,
            )

    c.draw_text(
        margin_x,
        height - 28,
        f"SCHEMA {SCHEMA_VERSION} | BATCH_SIZE <= {MAX_CONCURRENT_SESSIONS} | 0 ADS / 0 LOOTBOXES / 0 B CLOUD EGRESS",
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


def build_wave14_summary(
    *,
    mode: str,
    batch_size: int,
    resolved_slots: Sequence[Mapping[str, Any]],
    builds: Sequence[Mapping[str, Any]],
    records: Sequence[Mapping[str, Any]],
    catalog_source: Optional[str] = None,
    master_board_meta: Optional[Mapping[str, Any]] = None,
) -> Dict[str, Any]:
    """Assemble `summary.json` with strict `all_devices_zero_egress_verified` accounting."""
    ts = dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    total = len(records)
    passing = sum(
        1 for r in records if str(r.get("session_status", "")).lower() == "passed"
    )
    zero_eg = sum(1 for r in records if r.get("zero_egress_verified") is True)
    full_10_frames = sum(
        1 for r in records if int(r.get("named_wave14_frames_count") or 0) == len(EXPECTED_WAVE14_MILESTONES)
    )
    total_frames = sum(len(r.get("screenshot_paths") or []) for r in records)
    healthy_frames = sum(int(r.get("healthy_frames_count") or 0) for r in records)

    if mode == "live":
        all_ok = (
            total > 0
            and passing == total
            and zero_eg == total
            and full_10_frames == total
        )
        trust = "live_real_device_verified" if all_ok else "live_partial_or_failed"
    else:
        trust = "dry_run_plan_only"

    return {
        "schema_version": SCHEMA_VERSION,
        "suite": SUITE_NAME,
        "timestamp_utc": ts,
        "mode": mode,
        "trust_state": trust,
        "catalog_source": catalog_source,
        "concurrency_limit": batch_size,
        "expected_milestones_per_device": list(EXPECTED_WAVE14_MILESTONES),
        "devices_total": total,
        "devices_passing": passing,
        "devices_zero_egress_verified": zero_eg,
        "all_devices_zero_egress_verified": bool(total > 0 and zero_eg == total),
        "devices_all_10_frames_captured": full_10_frames,
        "total_screenshots_pulled": total_frames,
        "total_healthy_frames": healthy_frames,
        "master_contact_sheet": dict(master_board_meta) if master_board_meta else None,
        "device_resolution": list(resolved_slots),
        "builds": list(builds),
        "devices": list(records),
    }


def render_wave14_report_markdown(summary: Mapping[str, Any]) -> str:
    """Render structured `report.md` summarizing all 6 real devices and 60 named frames."""
    tot = summary.get("devices_total", 0)
    lines: List[str] = [
        "# Wave 14 Live Physical-Device BrowserStack Verification Report",
        "",
        "## Playable Swipe-Arcade, Top-Charts Widgets, Innovative UIs & Local 6-Model Mix",
        "",
        f"- **Schema Version:** `{summary.get('schema_version')}`",
        f"- **Mode / Trust State:** `{summary.get('mode')}` / `{summary.get('trust_state')}`",
        f"- **Timestamp (UTC):** `{summary.get('timestamp_utc')}`",
        f"- **Concurrency Cap:** `batch_size <= {summary.get('concurrency_limit')}` (`MAX_CONCURRENT_SESSIONS = 2`)",
        f"- **Physical Devices Passing:** `{summary.get('devices_passing')}/{tot}`",
        f"- **Devices Zero Egress Verified (`0 B` Cloud TX):** `{summary.get('devices_zero_egress_verified')}/{tot}` (`all_devices_zero_egress_verified = {summary.get('all_devices_zero_egress_verified')}`)",
        f"- **Devices With All 10 Named Frames:** `{summary.get('devices_all_10_frames_captured')}/{tot}`",
        f"- **Total Real-Device Screenshots Pulled / Healthy:** `{summary.get('total_screenshots_pulled')}` / `{summary.get('total_healthy_frames')}`",
        "",
        "## Physical Real-Device Verification Matrix (`6` Devices x `10` Frames = `60` PNGs)",
        "",
        "| Slot | Platform | Form Factor | Physical Device | Status | Named PNGs | Healthy | 2-Col Folio | Cloud Egress | Build / Session |",
        "|---|---|---|---|---|---|---|---|---|---|",
    ]
    for rec in summary.get("devices") or []:
        slot_id = str(rec.get("slot_id") or "-")
        plat = str(rec.get("platform") or "").upper()
        ff = str(rec.get("form_factor") or "phone")
        dev = str(rec.get("device_key") or rec.get("resolved_device") or "unknown")
        st = str(rec.get("session_status") or "planned").upper()
        n_named = int(rec.get("named_wave14_frames_count") or 0)
        n_healthy = int(rec.get("healthy_frames_count") or 0)
        spread = "YES" if rec.get("tablet_two_column_folio_spread_detected") else ("N/A (Phone)" if ff == "phone" else "NO")
        eg = "0 B VERIFIED" if rec.get("zero_egress_verified") else "UNVERIFIED"
        bid = str(rec.get("build_id") or "-")[:10]
        sid = str(rec.get("session_id") or "-")[:10]
        lines.append(
            f"| `{slot_id}` | {plat} | {ff} | `{dev}` | **{st}** | `{n_named}/10` | `{n_healthy}/10` | {spread} | `{eg}` | `{bid}` / `{sid}` |"
        )

    lines.extend(
        [
            "",
            "## 10 Canonical Interactive Scenarios & Named Screenshots Captured Per Device",
            "",
            "1. `01_fox_lane_dodge_day_gameplay`: Swipe-Arcade Studio (`swipe_arcade_studio_sheet`) — 3 live turns (`Right`, `Jump`, `Left`) in Kaleido Archival Day (`#F4EFE4`).",
            "2. `02_fox_lane_dodge_nocturne_night`: Live 1-tap polarity switch to Nocturne Intaglio Night (`#101210`) + `Duck` & `Stay` turns.",
            "3. `03_vellum_2048_swipe_press`: Vellum 2048 Tile Press (`vellum_2048_board`) after live `Left`, `Up`, `Right` merges.",
            "4. `04_inbox_zero_4way_triage_ai_draft`: Inbox Zero 4-Way Swipe Triage with instant local `Qwen3.5-0.8B-Q4_K_M` draft preview (`0 B` egress).",
            "5. `05_swipe_arcade_8app_model_mix_catalog`: 8-App Sovereign Arcade & Productivity Catalog + shipped local model-mix pipeline.",
            "6. `06_top_charts_widgy_mononote_streaks_day`: Top-Charts Studio (`top_charts_studio_sheet`) in Kaleido Archival Day — Widgy 4-Col Bento + Mononote 1-Pin + Streaks 24-Grid + Shortcuts 4-Step Focus Macro Receipt.",
            "7. `07_top_charts_drafts_things3_magic_plus_fantastical`: Drafts 0 ms Router + Things 3 Magic-Plus (`+`) spatial slot insert + Fantastical offline NLP ribbon.",
            "8. `08_top_charts_onesec_breathing_camscanner_pq_pdf_night`: Nocturne Intaglio Night — One Sec breathing airlock + CamScanner `Mirage-UI-51M` quad scan + `ML-DSA-65` PQ PDF signature seal.",
            "9. `09_top_charts_16app_platform_leaders_matrix`: Complete 16-App iOS/Android Top-Charts Leaders Matrix & `RFC1918 LAN mTLS 1.3 + ML-KEM-768` Continuity Bridge.",
            "10. `10_enablement_local_6model_mix_and_lora_soup_verified`: Endpoint Enablement Studio Section 5 — verified 6-Model Local Mix & 16-LoRA Soup (`alpha*=0.4278`, `VERIFIED · 16/16 LORA · 0 B`).",
            "",
        ]
    )
    board_meta = summary.get("master_contact_sheet")
    if isinstance(board_meta, Mapping) and board_meta.get("path"):
        lines.extend(
            [
                "## Master Visual Contact Sheet",
                "",
                f"- **File:** `{board_meta.get('path')}`",
                f"- **Dimensions:** `{board_meta.get('width')}x{board_meta.get('height')}` px (`{board_meta.get('size_bytes')}` bytes)",
                f"- **SHA-256:** `{board_meta.get('sha256')}`",
                "",
            ]
        )
    return "\n".join(lines)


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
) -> Tuple[List[Dict[str, Any]], List[Dict[str, Any]]]:
    plat = platform.strip().lower()
    api_base = tour.ESPRESSO_API if plat == "android" else tour.XCUITEST_API
    batches = plan_wave14_batches(resolved_slots, plat, batch_size=batch_size)
    if not batches:
        return [], []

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
            payload = build_wave14_payload(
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
            raise RuntimeError(f"Failed to start BrowserStack {plat} Wave 14 build for {devs}")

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

            # Remove any stale PNGs in shots_dir from prior retries on this slot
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
            parsed = parse_wave14_logs(log_texts)

            pulled_shots: List[pathlib.Path] = []
            video_url = detail.get("video") or detail.get("video_url")
            for tc in tcs:
                if not video_url and isinstance(tc.get("video"), str):
                    video_url = tc["video"].split("#")[0]

            if isinstance(video_url, str) and video_url.startswith("http"):
                clean_video_url = video_url.split("#")[0]
                mp4_path = dev_dir / "session_video.mp4"
                got_mp4 = False
                for _ in range(5):
                    if (
                        wave9._download_asset(clean_video_url, mp4_path, user, key)
                        and mp4_path.stat().st_size >= 4096
                    ):
                        got_mp4 = True
                        break
                    time.sleep(3.5)
                if got_mp4:
                    dur = wave9._probe_video_duration(mp4_path)
                    recs_m = list(parsed.get("receipts") or [])
                    if any(r.get("milestones") for r in recs_m):
                        pulled_shots.extend(
                            extract_wave14_named_frames(
                                mp4_path,
                                tcs,
                                recs_m,
                                shots_dir,
                                dur,
                                crop_pillarbox=(plat == "android"),
                            )
                        )

            expected_set = {m.lower() for m in EXPECTED_WAVE14_MILESTONES}
            named_count = sum(1 for p in pulled_shots if p.stem.lower() in expected_set)
            audits = [tour.analyze_frame_visual_health(p) for p in pulled_shots if p.is_file()]
            healthy_count = sum(1 for a in audits if a.get("non_blank_healthy"))

            violations = list(parsed["violations"])
            if named_count < len(EXPECTED_WAVE14_MILESTONES):
                violations.append(
                    f"captured_named_frames={named_count}_expected_{len(EXPECTED_WAVE14_MILESTONES)}"
                )
            if (
                not parsed["zero_egress_verified"]
                or not parsed["all_wave14_assertions_verified"]
                or violations
            ):
                sess_status = "failed"

            rec_entry = {
                "slot_id": slot["slot_id"],
                "platform": plat,
                "role": slot["role"],
                "form_factor": slot["form_factor"],
                "device_group": slot["device_group"],
                "device_key": dkey,
                "build_id": build_id,
                "session_id": sid,
                "dashboard_url": dash_url,
                "session_status": sess_status,
                "testcases_passed": tc_pass,
                "testcases_total": len(tcs),
                "zero_egress_verified": parsed["zero_egress_verified"],
                "all_wave14_assertions_verified": parsed["all_wave14_assertions_verified"],
                "tablet_two_column_folio_spread_detected": parsed[
                    "tablet_two_column_folio_spread_detected"
                ],
                "ambient_egress_bytes": parsed["ambient_egress_bytes"],
                "named_wave14_frames_count": named_count,
                "healthy_frames_count": healthy_count,
                "receipts": parsed["receipts"],
                "violations": violations,
                "screenshot_paths": [str(p) for p in pulled_shots],
                "screenshot_audits": audits,
            }
            sanitized_rec = wave12.sanitize_text(json.dumps(rec_entry, indent=2), user, key)
            (dev_dir / "parsed_receipt.json").write_text(
                sanitized_rec + "\n",
                encoding="utf-8",
            )
            records.append(rec_entry)

    return builds, records


def parse_args(argv: Optional[Sequence[str]] = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dry-run", action="store_true")
    parser.add_argument("--execute-android", action="store_true")
    parser.add_argument("--execute-ios", action="store_true")
    parser.add_argument("--execute-all", action="store_true")
    parser.add_argument("--preserve-passing", action="store_true")
    parser.add_argument("--slots", type=str, default="")
    parser.add_argument(
        "--exclude-devices",
        type=str,
        default="",
        help="Comma-separated BrowserStack device keys to exclude (triggers documented slot fallbacks).",
    )
    parser.add_argument(
        "--no-network-profile",
        action="store_true",
        help="Omit BrowserStack networkProfile (needed on iOS 18.6 for Apple ppq.apple.com xctrunner trust).",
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
    run_android = bool(args.execute_android or args.execute_all)
    run_ios = bool(args.execute_ios or args.execute_all)
    slot_filter = {s.strip() for s in str(args.slots or "").split(",") if s.strip()}

    if args.dry_run or not (run_android or run_ios):
        selected_dry = [
            s for s in WAVE14_SLOTS if not slot_filter or s.slot_id in slot_filter
        ]
        resolved_dry = resolve_wave14_slots(selected_dry, None, allow_unverified=True)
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
                "named_wave14_frames_count": 0,
                "healthy_frames_count": 0,
                "screenshot_paths": [],
            }
            for r in resolved_dry
        ]
        board_meta = render_wave14_master_board(
            dry_records,
            args.output_dir / "wave14_real_device_master_board.png",
            mode="dry_run",
        )
        summary = build_wave14_summary(
            mode="dry_run",
            batch_size=batch_size,
            resolved_slots=resolved_dry,
            builds=[],
            records=dry_records,
            catalog_source="offline_plan",
            master_board_meta=board_meta,
        )
        (args.output_dir / "summary.json").write_text(
            json.dumps(summary, indent=2) + "\n",
            encoding="utf-8",
        )
        (args.output_dir / "report.md").write_text(
            render_wave14_report_markdown(summary) + "\n",
            encoding="utf-8",
        )
        return 0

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
                if (
                    isinstance(rec, dict)
                    and rec.get("slot_id")
                    and rec.get("session_status") == "passed"
                    and rec.get("zero_egress_verified") is True
                    and rec.get("all_wave14_assertions_verified") is True
                    and int(rec.get("named_wave14_frames_count") or 0)
                    == len(EXPECTED_WAVE14_MILESTONES)
                ):
                    existing_records[str(rec["slot_id"])] = rec
        except (OSError, ValueError):
            pass

    selected = [
        s
        for s in WAVE14_SLOTS
        if ((s.platform == "android" and run_android) or (s.platform == "ios" and run_ios))
        and (not slot_filter or s.slot_id in slot_filter)
        and s.slot_id not in existing_records
    ]
    resolved = (
        resolve_wave14_slots(selected, catalog, allow_unverified=False) if selected else []
    )

    new_builds: List[Dict[str, Any]] = []
    new_records: List[Dict[str, Any]] = []
    if run_android and any(s.get("platform") == "android" for s in resolved):
        b_a, r_a = _execute_platform(
            platform="android",
            app_artifact=args.android_apk,
            test_artifact=args.android_test_apk,
            resolved_slots=resolved,
            output_dir=args.output_dir,
            user=user,
            key=key,
            batch_size=batch_size,
            omit_network_profile=bool(args.no_network_profile),
        )
        new_builds.extend(b_a)
        new_records.extend(r_a)

    if run_ios and any(s.get("platform") == "ios" for s in resolved):
        b_i, r_i = _execute_platform(
            platform="ios",
            app_artifact=args.ios_ipa,
            test_artifact=args.ios_runner_zip,
            resolved_slots=resolved,
            output_dir=args.output_dir,
            user=user,
            key=key,
            batch_size=batch_size,
            omit_network_profile=bool(args.no_network_profile),
        )
        new_builds.extend(b_i)
        new_records.extend(r_i)

    merged_by_slot = dict(existing_records)
    for rec in new_records:
        merged_by_slot[str(rec["slot_id"])] = rec
    ordered_recs = [
        merged_by_slot[s.slot_id] for s in WAVE14_SLOTS if s.slot_id in merged_by_slot
    ]

    merged_res_by_slot = dict(existing_resolutions)
    for res_row in resolved:
        merged_res_by_slot[str(res_row["slot_id"])] = dict(res_row)
    ordered_res = [
        merged_res_by_slot[s.slot_id]
        for s in WAVE14_SLOTS
        if s.slot_id in merged_res_by_slot
    ]

    board_meta = render_wave14_master_board(
        ordered_recs,
        args.output_dir / "wave14_real_device_master_board.png",
        mode="live",
    )
    summary = build_wave14_summary(
        mode="live",
        batch_size=batch_size,
        resolved_slots=ordered_res,
        builds=existing_builds + new_builds,
        records=ordered_recs,
        catalog_source=catalog_source,
        master_board_meta=board_meta,
    )
    sanitized_summary = wave12.sanitize_text(json.dumps(summary, indent=2), user, key)
    (args.output_dir / "summary.json").write_text(
        sanitized_summary + "\n",
        encoding="utf-8",
    )
    sanitized_report = wave12.sanitize_text(render_wave14_report_markdown(summary), user, key)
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
        f"[complete] trust_state={trust} {passing}/{tot} PASS | frames={frames} | 0 B egress {zero_eg}/{tot}",
        flush=True,
    )
    return 0 if trust == "live_real_device_verified" else 1


if __name__ == "__main__":
    raise SystemExit(main())
