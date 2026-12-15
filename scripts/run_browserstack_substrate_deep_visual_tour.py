#!/usr/bin/env python3
"""BrowserStack 10-Device Full-Substrate-App 9-Screen Deep Visual Tour & Pixel Inspector.

Installs the real Selfware Substrate App (Android APK + iOS/iPadOS IPA) across 10 diverse
physical BrowserStack devices (`6` Android phones/tablets + `4` iPhones/iPads, `batch_size <= 2`)
and walks all 9 core screens of the Substrate App:
  01. Root Home Voice Morph Shell (`0 B CLOUD` Air-Gap + `FloatingPhiOrb`)
  02. Unified 10-Studio Bento Switcher + Singularity & Model Doctor Launcher Cards
  03. Self-Singularity & Privacy Journey (`SovereignSingularityJourneySheet`)
  04. 10-Axis Model Doctor & `swpass-v1` Safety Passports (`SovereignModelHealthSheet`)
  05. All-6 Flowy Artistic Loading Canvases (`SovereignFlowyLoadingGallery`)
  06. 100-App Live UI Sculptor Dark (`cyber_acid` + `tactile_hardware` + Fox Wax Seal)
  07. 100-App Live UI Sculptor Light (`nordic_frost` + `frosted_glass`, Dark/Light delta >= 0.22)
  08. Automation Data-Flow & Cron/Trigger DAG Visualizer (`SADG v1`)
  09. Invisible Forces & Wave 5 Frontier Shield + Non-NFC Caregiver QR Check-In

100% Python 3.9+ standard-library only (`--without-pip` bare-venv safe).
In-memory credentials only; zero secret persistence.
"""

from __future__ import annotations

import argparse
from dataclasses import dataclass
import datetime as dt
import hashlib
import json
import math
import pathlib
import sys
import time
from typing import Any, Dict, List, Mapping, Optional, Sequence, Set, Tuple

SCRIPT_DIR = pathlib.Path(__file__).resolve().parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

import run_browserstack_invisible_forces_and_coach as ifc  # noqa: E402
import run_browserstack_realworld_conditions as rw  # noqa: E402
import run_browserstack_wave9_visual_craft as wave9  # noqa: E402
import run_browserstack_wave12_frontier_shield_and_care as wave12  # noqa: E402

SCHEMA_VERSION = "selfware-bs-substrate-deep-visual-tour/1.0"
SUITE_NAME = "browserstack_substrate_full_app_deep_visual_tour"
RECEIPT_MARKER = "SELFWARE_SUBSTRATE_DEEP_VISUAL_RECEIPT:"
MAX_CONCURRENT_SESSIONS = 2

ESPRESSO_API = wave9.ESPRESSO_API
XCUITEST_API = wave9.XCUITEST_API
DEFAULT_MCP_CONFIG_PATHS = wave12.DEFAULT_MCP_CONFIG_PATHS

DEFAULT_ANDROID_APK = wave12.DEFAULT_ANDROID_APK
DEFAULT_ANDROID_TEST_APK = wave12.DEFAULT_ANDROID_TEST_APK
DEFAULT_IOS_IPA = pathlib.Path(
    "/tmp/sw-substrate-tour-ios-pkg/SelfwareSubstrate-ios-arm64.ipa"
)
DEFAULT_IOS_RUNNER_ZIP = pathlib.Path(
    "/tmp/sw-substrate-tour-ios-pkg/SelfwareSubstrateRealDeviceUITests-Runner.zip"
)
DEFAULT_OUTPUT_DIR = pathlib.Path(
    "/Users/ivo/.gemini/antigravity-cli/brain/90e50ec0-cd2a-463e-95e5-3560cbc1c639/"
    "browserstack_substrate_deep_visual_tour"
)

ANDROID_TEST_CLASSES: Tuple[str, ...] = (
    "design.selfware.substrate.SubstrateFullAppDeepVisualTourInstrumentedTest",
)
IOS_ONLY_TESTING: Tuple[str, ...] = (
    "SelfwareSubstrateRealDeviceUITests/SubstrateFullAppDeepVisualTourRealDeviceUITests",
)

TOUR_SCREEN_ORDER: Tuple[Tuple[str, str], ...] = (
    ("01_tour_home_voice_morph_shell", "01 HOME"),
    ("02_tour_studio_switcher_rail", "02 STUDIOS"),
    ("03_tour_singularity_journey_rank", "03 SINGULARITY"),
    ("04_tour_model_doctor_10axis", "04 DOCTOR"),
    ("05_tour_flowy_artistic_canvases", "05 FLOWY"),
    ("06_tour_sculptor_dark_fox_seal", "06 DARK+FOX"),
    ("07_tour_sculptor_light_nordic", "07 LIGHT"),
    ("08_tour_automation_dataflow_dag", "08 DATAFLOW"),
    ("09_tour_frontier_wave5_care_qr", "09 WAVE5+QR"),
)

REQUIRED_TOUR_FLAGS: Tuple[str, ...] = (
    "singularity_journey_verified",
    "model_doctor_10axis_verified",
    "flowy_loading_canvases_verified",
    "live_sculptor_dark_light_verified",
    "automation_dataflow_verified",
    "wave5_frontier_care_qr_verified",
)


@dataclass(frozen=True)
class TourDeviceSlot:
    slot_id: str
    platform: str
    device_group: str
    role: str
    form_factor: str
    preferred: str
    fallbacks: Tuple[str, ...] = ()
    min_os_major: int = 12


TARGET_DEVICE_SLOTS: Tuple[TourDeviceSlot, ...] = (
    TourDeviceSlot(
        slot_id="android_compact_s21",
        platform="android",
        device_group="dg7_android_flagship_vulkan",
        role="Compact 360dp Samsung OneUI Android 12 — Narrow viewport wrapping & hit-target stress test",
        form_factor="phone",
        preferred="Samsung Galaxy S21-12.0",
        fallbacks=("Samsung Galaxy S22-12.0", "Samsung Galaxy S23-13.0"),
        min_os_major=12,
    ),
    TourDeviceSlot(
        slot_id="android_pixel9_pro",
        platform="android",
        device_group="dg7_android_flagship_vulkan",
        role="Google Pixel 9 Pro Android 15 — Stock Pixel punch-hole & high-DPI OLED",
        form_factor="phone",
        preferred="Google Pixel 9 Pro-15.0",
        fallbacks=("Google Pixel 9-15.0", "Google Pixel 8 Pro-14.0"),
        min_os_major=14,
    ),
    TourDeviceSlot(
        slot_id="android_ultra_flagship",
        platform="android",
        device_group="dg8_android_adreno840_guard",
        role="Large 6.8in QHD+ Ultra Flagship — Wide phone aspect ratio & sharp corner insets",
        form_factor="phone",
        preferred="Samsung Galaxy S24 Ultra-14.0",
        fallbacks=("Samsung Galaxy S25 Ultra-15.0", "Samsung Galaxy S23 Ultra-13.0"),
        min_os_major=13,
    ),
    TourDeviceSlot(
        slot_id="android_midrange_a54",
        platform="android",
        device_group="dg6_android_legacy_nongms",
        role="Mainstream Mid-Range Android 13 — Mid-tier Exynos GPU & 1080p viewport",
        form_factor="phone",
        preferred="Samsung Galaxy A54-13.0",
        fallbacks=("Samsung Galaxy A52-11.0", "Google Pixel 8-14.0", "Google Pixel 7-13.0"),
        min_os_major=11,
    ),
    TourDeviceSlot(
        slot_id="android_oem_oneplus_xiaomi",
        platform="android",
        device_group="dg10_android_mediatek_dimensity",
        role="Third-Party Android OEM Skin (OnePlus / Xiaomi / Moto) — Cross-vendor inset & font metrics",
        form_factor="phone",
        preferred="OnePlus 11-13.0",
        fallbacks=(
            "OnePlus 12R-14.0",
            "OnePlus 9-11.0",
            "Xiaomi Redmi Note 11-11.0",
            "Motorola Moto G9 Play-10.0",
            "Google Pixel 7 Pro-13.0",
        ),
        min_os_major=10,
    ),
    TourDeviceSlot(
        slot_id="android_tablet_tab_a9_plus",
        platform="android",
        device_group="dg5_android_floor_tablet",
        role="11in 4 GB Non-NFC Budget Android 14 Tablet — 2-Column Bento & Non-NFC Caregiver QR",
        form_factor="tablet",
        preferred="Samsung Galaxy Tab A9 Plus-14.0",
        fallbacks=("Samsung Galaxy Tab S9-13.0", "Samsung Galaxy Tab S8-12.0"),
        min_os_major=12,
    ),
    TourDeviceSlot(
        slot_id="ios_compact_16e",
        platform="ios",
        device_group="dg2_ios_mid_iphone",
        role="Compact 375pt iPhone 16e iOS 18 — Narrowest modern iOS HIG >= 44pt & notch safe-area audit",
        form_factor="phone",
        preferred="iPhone 16e-18",
        fallbacks=("iPhone 16-18", "iPhone 14-16", "iPhone 13-16"),
        min_os_major=16,
    ),
    TourDeviceSlot(
        slot_id="ios_pro_16pro",
        platform="ios",
        device_group="dg3_ios_flagship_sme2",
        role="iPhone 16 Pro iOS 18.6 — Dynamic Island top clearance & ProMotion 393pt canvas",
        form_factor="phone",
        preferred="iPhone 16 Pro-18",
        fallbacks=("iPhone 15 Pro-17", "iPhone 16-18"),
        min_os_major=17,
    ),
    TourDeviceSlot(
        slot_id="ios_promax_large",
        platform="ios",
        device_group="dg3_ios_flagship_sme2",
        role="Large 430pt Pro Max iPhone — Max phone density & thumb reachability",
        form_factor="phone",
        preferred="iPhone 15 Pro Max-17",
        fallbacks=("iPhone 16 Pro Max-18", "iPhone 14 Pro Max-16", "iPhone 15 Plus-17"),
        min_os_major=16,
    ),
    TourDeviceSlot(
        slot_id="ipados_tablet_air13",
        platform="ios",
        device_group="dg4_ios_pro_tablet_m5",
        role="13in Non-NFC iPad Air iPadOS — 1024x1366pt wide tablet canvas & Non-NFC Caregiver QR",
        form_factor="tablet",
        preferred="iPad Air 13 2025-18",
        fallbacks=("iPad Air 13 2024-17", "iPad Pro 13 2024-17", "iPad Air 5-16"),
        min_os_major=16,
    ),
)


def clamp_batch_size(batch_size: int) -> int:
    return max(1, min(int(batch_size), MAX_CONCURRENT_SESSIONS))


def resolve_device_slots(
    slots: Sequence[TourDeviceSlot],
    catalog: Optional[Sequence[wave9.CatalogDevice]],
    *,
    allow_unverified: bool = False,
) -> List[Dict[str, Any]]:
    w9_slots = [
        wave9.Wave9DeviceSlot(
            slot_id=s.slot_id,
            platform=s.platform,
            role=s.role,
            form_factor=s.form_factor,
            preferred=s.preferred,
            fallbacks=s.fallbacks,
            min_os_major=s.min_os_major,
            include_wave7_regression=False,
        )
        for s in slots
    ]
    resolved = wave9.resolve_device_slots(
        w9_slots, catalog, allow_unverified=allow_unverified
    )
    group_by_slot = {s.slot_id: s.device_group for s in slots}
    for row in resolved:
        row["device_group"] = group_by_slot.get(str(row.get("slot_id") or ""), "unknown")
    return resolved


def build_tour_payload(
    *,
    platform: str,
    devices: Sequence[str],
    app_url: str = "bs://<app_id>",
    test_suite_url: str = "bs://<test_suite_id>",
    network_profile: str = "airplane-mode",
    batch_index: int = 1,
) -> Dict[str, Any]:
    plat = platform.strip().lower()
    if plat not in ("android", "ios"):
        raise ValueError(f"Unsupported platform: {platform}")
    capped_devices = list(devices)[:MAX_CONCURRENT_SESSIONS]
    if not capped_devices:
        raise ValueError(f"At least one {plat} device is required.")
    resolved_net = rw.normalize_network_profile_for_platform(network_profile, plat)
    env_params: Dict[str, str] = {
        "SELFWARE_QA_PROFILE": "substrate_full_app_deep_visual_tour",
        "SELFWARE_NETWORK_PROFILE": resolved_net,
        "SELFWARE_REQUIRE_ZERO_EGRESS": "1",
    }
    payload: Dict[str, Any] = {
        "app": app_url,
        "testSuite": test_suite_url,
        "devices": capped_devices,
        "deviceLogs": True,
        "video": True,
        "networkLogs": False,
        "networkProfile": resolved_net,
        "project": f"Selfware-v0.9.17-SubstrateDeepVisualTour-{plat.upper()}",
        "buildTag": f"substrate-deep-visual-tour-{plat}-b{batch_index}",
    }
    if plat == "android":
        payload["class"] = list(ANDROID_TEST_CLASSES)
        payload["instrumentationParameters"] = env_params
    else:
        payload["only-testing"] = list(IOS_ONLY_TESTING)
        payload["environmentVariables"] = env_params
    return payload


def parse_tour_logs(log_texts: Sequence[str]) -> Dict[str, Any]:
    combined = "\n".join(t for t in log_texts if t)
    receipts = wave9.extract_balanced_json_after(combined, RECEIPT_MARKER)
    traffic_deltas = [int(m.group(1)) for m in wave9.TRAFFICSTATS_RE.finditer(combined)]

    violations: List[str] = []
    egress_values: List[int] = list(traffic_deltas)
    for td in traffic_deltas:
        if td > 0:
            violations.append(f"Non-zero TrafficStats UID TX delta={td} B")

    dedup_receipts: List[Dict[str, Any]] = []
    seen_sigs: Set[str] = set()
    for r in receipts:
        sig = json.dumps(r, sort_keys=True)
        if sig not in seen_sigs:
            seen_sigs.add(sig)
            dedup_receipts.append(r)

    flag_states: Dict[str, bool] = {f: False for f in REQUIRED_TOUR_FLAGS}
    screens_verified_count = 0
    dark_light_delta = 0.0

    for r in dedup_receipts:
        for k in ("ambient_egress_bytes", "cloud_egress_bytes"):
            val = r.get(k)
            if isinstance(val, int) and not isinstance(val, bool):
                egress_values.append(val)
                if val > 0:
                    violations.append(f"Non-zero {k}={val}")
        if r.get("zero_egress_verified") is False:
            violations.append("Receipt reported zero_egress_verified=false")

        screens_verified_count = max(
            screens_verified_count, int(r.get("screens_verified_count") or 0)
        )
        dark_light_delta = max(
            dark_light_delta, float(r.get("dark_light_luminance_delta") or 0.0)
        )

        for flag in REQUIRED_TOUR_FLAGS:
            if r.get(flag) is True:
                flag_states[flag] = True
            elif r.get(flag) is False:
                violations.append(f"{flag}=false")

        if int(r.get("touch_target_violations_count") or 0) > 0:
            violations.append(
                f"touch_target_violations_count={r.get('touch_target_violations_count')}"
            )
        if int(r.get("clipped_elements_count") or 0) > 0:
            violations.append(
                f"clipped_elements_count={r.get('clipped_elements_count')}"
            )

    if dedup_receipts:
        for flag, ok in flag_states.items():
            if not ok and f"{flag}=false" not in violations:
                violations.append(f"missing_flag:{flag}")

    has_egress_proof = bool(egress_values) and bool(dedup_receipts)
    max_egress = max(egress_values) if egress_values else None
    all_tour_ok = bool(dedup_receipts) and all(flag_states.values()) and len(violations) == 0
    zero_egress_verified = has_egress_proof and max_egress == 0 and len(violations) == 0

    out: Dict[str, Any] = {
        "receipts": dedup_receipts,
        "receipts_count": len(dedup_receipts),
        "traffic_stats_deltas": traffic_deltas,
        "ambient_egress_bytes": max_egress,
        "has_egress_proof": has_egress_proof,
        "zero_egress_verified": zero_egress_verified,
        "all_tour_screens_verified": all_tour_ok,
        "screens_verified_count": screens_verified_count,
        "dark_light_luminance_delta": round(dark_light_delta, 4),
        "violations": violations,
    }
    out.update(flag_states)
    return out


def analyze_frame_visual_health(png_path: pathlib.Path) -> Dict[str, Any]:
    """Decode a real-device PNG frame via pure stdlib and measure top/center/bottom zone luminance & saturation."""
    raw = png_path.read_bytes()
    img = wave9.crop_black_pillarbox(wave9.decode_png_bytes(raw))
    w, h = img.width, img.height
    step_x = max(1, w // 48)
    step_y = max(1, h // 72)
    top_y_cut = max(1, int(h * 0.12))
    bot_y_cut = min(h - 1, int(h * 0.88))

    all_luma: List[float] = []
    top_luma: List[float] = []
    mid_luma: List[float] = []
    bot_luma: List[float] = []
    sat_vals: List[float] = []

    data = img.rgb
    for y in range(0, h, step_y):
        row_off = y * w * 3
        for x in range(0, w, step_x):
            off = row_off + x * 3
            r = data[off] / 255.0
            g = data[off + 1] / 255.0
            b = data[off + 2] / 255.0
            lum = 0.2126 * r + 0.7152 * g + 0.0722 * b
            mx = max(r, g, b)
            mn = min(r, g, b)
            sat = (mx - mn) / mx if mx > 1e-4 else 0.0
            all_luma.append(lum)
            sat_vals.append(sat)
            if y < top_y_cut:
                top_luma.append(lum)
            elif y >= bot_y_cut:
                bot_luma.append(lum)
            else:
                mid_luma.append(lum)

    n = max(1, len(all_luma))
    mean_y = sum(all_luma) / n
    var_y = max(0.0, sum((v - mean_y) ** 2 for v in all_luma) / n)
    std_y = math.sqrt(var_y)
    sorted_luma = sorted(all_luma)
    p05 = sorted_luma[min(len(sorted_luma) - 1, int(0.05 * len(sorted_luma)))]
    p95 = sorted_luma[min(len(sorted_luma) - 1, int(0.95 * len(sorted_luma)))]
    dyn_contrast = (p95 + 0.05) / (p05 + 0.05)

    return {
        "name": png_path.stem,
        "path": str(png_path),
        "cropped_width_px": w,
        "cropped_height_px": h,
        "aspect_ratio": round(h / max(1.0, float(w)), 3),
        "mean_luminance": round(mean_y, 4),
        "std_luminance": round(std_y, 4),
        "top_zone_luminance": round(sum(top_luma) / max(1, len(top_luma)), 4),
        "center_zone_luminance": round(sum(mid_luma) / max(1, len(mid_luma)), 4),
        "bottom_zone_luminance": round(sum(bot_luma) / max(1, len(bot_luma)), 4),
        "p95_p05_contrast_ratio": round(dyn_contrast, 2),
        "mean_saturation": round(sum(sat_vals) / max(1, len(sat_vals)), 4),
        "non_blank_healthy": std_y >= 0.015 and dyn_contrast >= 1.35,
    }


def render_9screen_visual_matrix(
    device_records: Sequence[Mapping[str, Any]],
    output_path: pathlib.Path,
    *,
    title: str = "SELFWARE SUBSTRATE APP: MULTI-DEVICE 9-SCREEN DEEP VISUAL INSPECTION MATRIX",
    mode: str = "live",
    timestamp_utc: Optional[str] = None,
) -> Dict[str, Any]:
    """Render a 9-column (`01 HOME` .. `09 WAVE5+QR`) x N-device visual inspection PNG matrix."""
    ts = timestamp_utc or dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%d %H:%M UTC")
    cols = len(TOUR_SCREEN_ORDER)
    tile_w, tile_h = 184, 310
    pad_x, pad_y = 10, 14
    row_header_h = 40
    row_h = row_header_h + tile_h + 32
    margin_x = 22
    header_h = 106
    width = margin_x * 2 + cols * tile_w + (cols - 1) * pad_x
    rows = max(1, len(device_records))
    height = header_h + rows * (row_h + pad_y) + 42

    bg = (11, 17, 32)
    panel = (17, 24, 39)
    tile_bg = (22, 32, 52)
    border = (45, 62, 92)
    fg = (241, 245, 249)
    muted = (148, 163, 184)
    green = (16, 185, 129)
    amber = (245, 158, 11)
    rose = (244, 63, 94)

    c = wave9._Canvas(width, height, bg)
    c.fill_rect(margin_x, 14, width - margin_x, 90, panel)
    c.stroke_rect(margin_x, 14, width - margin_x, 90, border, t=1)
    c.draw_text(margin_x + 16, 26, title, fg, scale=2, max_px=width - 80)

    pass_cnt = sum(
        1 for r in device_records if str(r.get("session_status", "")).lower() == "passed"
    )
    zero_cnt = sum(1 for r in device_records if r.get("zero_egress_verified"))
    total_frames = sum(len(r.get("screenshot_paths") or []) for r in device_records)
    sub = (
        f"MODE: {mode.upper()} | DEVICES: {pass_cnt}/{len(device_records)} PASS | "
        f"FRAMES: {total_frames} | 0 B EGRESS: {zero_cnt}/{len(device_records)} | {ts}"
    )
    c.draw_text(
        margin_x + 16,
        56,
        sub,
        green if (device_records and pass_cnt == len(device_records) and zero_cnt == len(device_records)) else amber,
        scale=2,
        max_px=width - 80,
    )

    for r_idx, rec in enumerate(device_records):
        ry = header_h + r_idx * (row_h + pad_y)
        c.fill_rect(margin_x, ry, width - margin_x, ry + row_h, panel)
        c.stroke_rect(margin_x, ry, width - margin_x, ry + row_h, border, t=1)

        dev_label = str(rec.get("device_key") or "UNKNOWN")
        plat = str(rec.get("platform") or "").upper()
        ff = str(rec.get("form_factor") or "").upper()
        dg = str(rec.get("device_group") or "")
        st = str(rec.get("session_status") or "planned").upper()
        dld = rec.get("dark_light_luminance_delta") or 0.0
        st_col = green if st == "PASSED" else (rose if st == "FAILED" else amber)
        c.draw_text(
            margin_x + 14,
            ry + 11,
            f"{plat} {ff} | {dev_label} ({dg}) | DARK-LIGHT DELTA {dld:.2f}",
            fg,
            scale=2,
            max_px=width - 420,
        )
        eg_txt = "0 B EGRESS" if rec.get("zero_egress_verified") else "EGRESS CHK"
        c.draw_text(
            width - margin_x - 320,
            ry + 11,
            f"{st} | {eg_txt}",
            st_col,
            scale=2,
            max_px=306,
        )

        shots = [
            pathlib.Path(p)
            for p in (rec.get("screenshot_paths") or [])
            if pathlib.Path(p).is_file()
        ]
        chosen_by_col: List[Optional[pathlib.Path]] = [None] * cols
        used: Set[pathlib.Path] = set()
        for col_idx, (prefix_key, _col_label) in enumerate(TOUR_SCREEN_ORDER):
            short_num = prefix_key[:3]  # "01_", "02_", ...
            for sp in shots:
                low = sp.stem.lower()
                if sp not in used and (prefix_key in low or low.startswith(short_num)):
                    chosen_by_col[col_idx] = sp
                    used.add(sp)
                    break
        for col_idx in range(cols):
            if chosen_by_col[col_idx] is None:
                for sp in shots:
                    if sp not in used:
                        chosen_by_col[col_idx] = sp
                        used.add(sp)
                        break

        for col_idx, (_prefix_key, col_label) in enumerate(TOUR_SCREEN_ORDER):
            tx = margin_x + col_idx * (tile_w + pad_x)
            ty = ry + row_header_h
            c.fill_rect(tx, ty, tx + tile_w, ty + tile_h, tile_bg)
            c.stroke_rect(tx, ty, tx + tile_w, ty + tile_h, border, t=1)
            sp_opt = chosen_by_col[col_idx]
            if sp_opt is not None:
                try:
                    decoded = wave9.crop_black_pillarbox(
                        wave9.decode_png_bytes(sp_opt.read_bytes())
                    )
                    scale_fit = min((tile_w - 6) / decoded.width, (tile_h - 6) / decoded.height)
                    nw = max(1, int(round(decoded.width * scale_fit)))
                    nh = max(1, int(round(decoded.height * scale_fit)))
                    thumb = wave9.resize_rgb_image(decoded, nw, nh)
                    c.blit(tx + (tile_w - nw) // 2, ty + (tile_h - nh) // 2, thumb)
                except Exception:
                    c.draw_text(tx + 10, ty + tile_h // 2, "ERR", rose, scale=2, max_px=tile_w - 20)
            else:
                c.draw_text(
                    tx + 16,
                    ty + tile_h // 2,
                    "PLAN" if mode != "live" else "MISS",
                    muted,
                    scale=2,
                    max_px=tile_w - 32,
                )
            c.draw_text(tx + 6, ty + tile_h + 8, col_label, muted, scale=1, max_px=tile_w - 12)

    c.draw_text(
        margin_x,
        height - 26,
        f"SCHEMA {SCHEMA_VERSION} | BATCH_SIZE <= {MAX_CONCURRENT_SESSIONS} | 9-SCREEN SUBSTRATE VISUAL TOUR",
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


def _launch_tour_build_with_fallback(
    *,
    api_base: str,
    plat: str,
    batch_devs: Sequence[str],
    remaining_pool: List[str],
    app_url: str,
    suite_url: str,
    network_profile: str,
    batch_index: int,
    user: str,
    key: str,
) -> Tuple[int, str, Dict[str, Any], List[str]]:
    fallback_notes: List[str] = []
    cur_devs = list(batch_devs)
    cur_net: Optional[str] = network_profile
    if plat == "ios" and any("ipad" in d.lower() for d in cur_devs):
        fallback_notes.append("ipad_batch_omit_networkProfile (BrowserStack iPadOS forbids no-network)")
        cur_net = None
    device_swaps = 0

    for _attempt in range(8):
        payload = build_tour_payload(
            platform=plat,
            devices=cur_devs,
            app_url=app_url,
            test_suite_url=suite_url,
            network_profile=cur_net or "no-network",
            batch_index=batch_index,
        )
        if cur_net is None:
            payload.pop("networkProfile", None)

        code, body = wave9._curl_call(
            "POST", f"{api_base}/build", user, key, json_body=payload, timeout=120
        )
        resp = json.loads(body) if body.strip() else {}
        if code in (200, 201) and resp.get("build_id"):
            return code, body, payload, fallback_notes

        low_body = body.lower()
        clean_err = wave12.sanitize_text(body, user, key).replace("\n", " ")[:180]
        if code == 422 and cur_net == "airplane-mode" and (
            "invalid_network_profile" in low_body or "networkprofile" in low_body or "feature_not_supported" in low_body
        ):
            fallback_notes.append(f"networkProfile:airplane-mode->no-network ({clean_err})")
            cur_net = "no-network"
            continue

        if code == 422 and remaining_pool and device_swaps < 2 and (
            "feature_not_supported" in low_body or "device" in low_body
        ):
            bad_devs = [d for d in cur_devs if d.rsplit("-", 1)[0].lower() in low_body]
            if not bad_devs and cur_devs:
                bad_devs = [cur_devs[0]]
            next_devs = [d for d in cur_devs if d not in bad_devs]
            while len(next_devs) < len(cur_devs) and remaining_pool:
                next_devs.append(remaining_pool.pop(0))
            if next_devs and next_devs != cur_devs:
                device_swaps += 1
                fallback_notes.append(f"substituted_device:{bad_devs}->pool ({clean_err})")
                cur_devs = next_devs
                continue

        if code in (400, 422) and cur_net is not None:
            fallback_notes.append(f"dropped_networkProfile ({clean_err})")
            cur_net = None
            continue

        return code, body, payload, fallback_notes

    return 422, '{"error":"exhausted_capability_fallbacks"}', {}, fallback_notes


def _build_tour_device_record(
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
    applied_conditions: Mapping[str, Any],
    capability_fallbacks: Sequence[str] = (),
) -> Dict[str, Any]:
    rec = ifc._build_device_record(
        slot=slot,
        device_key=device_key,
        build_id=build_id,
        session_id=session_id,
        dashboard_url=dashboard_url,
        session_status=session_status,
        tcs=tcs,
        parsed_logs=parsed_logs,
        screenshot_paths=screenshot_paths,
        applied_conditions=applied_conditions,
        capability_fallbacks=capability_fallbacks,
    )
    rec["device_group"] = slot.get("device_group", "unknown")
    rec["form_factor"] = slot.get("form_factor", "phone")
    rec["all_tour_screens_verified"] = bool(parsed_logs.get("all_tour_screens_verified"))
    rec["screens_verified_count"] = int(parsed_logs.get("screens_verified_count") or 0)
    rec["dark_light_luminance_delta"] = float(parsed_logs.get("dark_light_luminance_delta") or 0.0)
    for flag in REQUIRED_TOUR_FLAGS:
        rec[flag] = bool(parsed_logs.get(flag))

    frame_forensics: List[Dict[str, Any]] = []
    for sp in screenshot_paths:
        if sp.is_file():
            try:
                frame_forensics.append(analyze_frame_visual_health(sp))
            except Exception as exc:
                frame_forensics.append({"name": sp.stem, "path": str(sp), "error": str(exc)})
    rec["frame_forensics"] = frame_forensics
    rec["healthy_frames_count"] = sum(
        1 for f in frame_forensics if f.get("non_blank_healthy") is True
    )
    return rec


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
    network_profile: str = "airplane-mode",
    extra_pool_devices: Sequence[str] = (),
) -> Tuple[List[Dict[str, Any]], List[Dict[str, Any]]]:
    plat = platform.strip().lower()
    api_base = ESPRESSO_API if plat == "android" else XCUITEST_API
    batches = ifc.plan_execution_batches(resolved_slots, plat, batch_size=batch_size)
    if not batches:
        return [], []

    app_url = wave9._upload_bs_file(api_base, "app", app_artifact, "app_url", user, key)
    suite_url = wave9._upload_bs_file(
        api_base, "test-suite", test_artifact, "test_suite_url", user, key
    )

    builds_meta: List[Dict[str, Any]] = []
    records: List[Dict[str, Any]] = []
    remaining_pool = list(extra_pool_devices)

    for b_idx, batch_slots in enumerate(batches, 1):
        batch_devs = [str(s["resolved_device"]) for s in batch_slots]
        print(f"[launch] {plat} batch {b_idx}/{len(batches)}: {batch_devs}", flush=True)
        code, body, final_payload, fb_notes = _launch_tour_build_with_fallback(
            api_base=api_base,
            plat=plat,
            batch_devs=batch_devs,
            remaining_pool=remaining_pool,
            app_url=app_url,
            suite_url=suite_url,
            network_profile=network_profile,
            batch_index=b_idx,
            user=user,
            key=key,
        )
        resp = json.loads(body) if body.strip() else {}
        build_id = resp.get("build_id")
        applied_conditions = {"networkProfile": final_payload.get("networkProfile")}

        if code not in (200, 201) or not build_id:
            err_msg = wave12.sanitize_text(body, user, key)[:400]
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
                    _build_tour_device_record(
                        slot=sl,
                        device_key=str(sl["resolved_device"]),
                        build_id=None,
                        session_id=None,
                        dashboard_url=None,
                        session_status="launch_failed",
                        tcs=[],
                        parsed_logs={"violations": [f"HTTP {code}: {err_msg}"]},
                        screenshot_paths=[],
                        applied_conditions=applied_conditions,
                        capability_fallbacks=fb_notes,
                    )
                )
            continue

        dash_url = f"https://app-automate.browserstack.com/dashboard/v2/builds/{build_id}"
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
            if time.time() - t0 > 1200:
                build_json["status"] = "timedout"
                break

        print(
            f"[done]   {plat} batch {b_idx} build_id={build_id} status={build_json.get('status')}",
            flush=True,
        )
        builds_meta.append(
            {
                "batch": b_idx,
                "platform": plat,
                "build_id": build_id,
                "dashboard_url": dash_url,
                "status": build_json.get("status"),
                "devices": list(final_payload.get("devices") or batch_devs),
                "applied_conditions": applied_conditions,
                "capability_fallbacks": fb_notes,
            }
        )

        for sess in wave9._extract_build_sessions(build_json):
            raw_dev = str(sess["device"])
            sid = str(sess["session_id"])
            matched_slot = wave9._match_slot_for_device(raw_dev, batch_slots)
            dev_key = str(matched_slot.get("resolved_device") or raw_dev)
            dev_dir = output_dir / f"{plat}_{wave9.slugify(dev_key)}"
            shots_dir = dev_dir / "screenshots"
            shots_dir.mkdir(parents=True, exist_ok=True)

            cd, bd = wave9._curl_call(
                "GET", f"{api_base}/builds/{build_id}/sessions/{sid}", user, key, timeout=90
            )
            detail = json.loads(bd) if cd == 200 and bd.strip() else {}
            (dev_dir / "session_detail.json").write_text(
                wave12.sanitize_text(json.dumps(detail, indent=2), user, key) + "\n",
                encoding="utf-8",
            )

            tcs = wave9._iter_session_testcases(detail)
            tc_pass = sum(1 for tc in tcs if str(tc.get("status", "")).lower() == "passed")
            sess_status = str(
                detail.get("status")
                or (sess.get("info") or {}).get("status")
                or build_json.get("status")
                or "unknown"
            ).lower()
            if sess_status == "done" and tcs:
                sess_status = "passed" if tc_pass == len(tcs) else "failed"

            log_bodies = wave9._collect_session_logs(
                api_base, plat, build_id, sid, detail, tcs, dev_dir, user, key
            )
            parsed = parse_tour_logs(log_bodies)
            if sess_status == "passed" and (
                not parsed["zero_egress_verified"]
                or not parsed["all_tour_screens_verified"]
                or parsed["violations"]
            ):
                sess_status = "failed"

            pulled_shots: List[pathlib.Path] = []
            video_url = detail.get("video") or detail.get("video_url")
            direct_urls: List[str] = []
            for tc in tcs:
                if not video_url and isinstance(tc.get("video"), str):
                    video_url = tc["video"]
                if isinstance(tc.get("screenshots"), list):
                    for su in tc["screenshots"]:
                        if isinstance(su, str) and su.startswith("http"):
                            direct_urls.append(su)

            # Prefer aligned milestone frames named 01_tour_..09_tour_ from video
            if isinstance(video_url, str) and video_url.startswith("http"):
                mp4_path = dev_dir / "session_video.mp4"
                got_mp4 = False
                for _vid_try in range(4):
                    if wave9._download_asset(video_url, mp4_path, user, key) and mp4_path.stat().st_size >= 4096:
                        got_mp4 = True
                        break
                    time.sleep(3.5)
                if got_mp4:
                    dur = wave9._probe_video_duration(mp4_path)
                    receipts = list(parsed.get("receipts") or [])
                    if any(r.get("milestones") for r in receipts):
                        pulled_shots.extend(
                            wave9.extract_aligned_milestone_frames(
                                mp4_path, tcs, receipts, shots_dir, dur
                            )
                        )
                    if len(pulled_shots) < 5 and dur > 0.5:
                        pulled_shots.extend(
                            ifc._extract_evenly_spaced_video_frames(
                                mp4_path, tcs, shots_dir, dur, num_frames=9
                            )
                        )

            for idx_s, su in enumerate(direct_urls, 1):
                out_p = shots_dir / f"bs_direct_{idx_s:02d}.png"
                if wave9._download_asset(su, out_p, user, key):
                    pulled_shots.append(out_p)

            rec = _build_tour_device_record(
                slot=matched_slot,
                device_key=dev_key,
                build_id=build_id,
                session_id=sid,
                dashboard_url=dash_url,
                session_status=sess_status,
                tcs=tcs,
                parsed_logs=parsed,
                screenshot_paths=pulled_shots,
                applied_conditions=applied_conditions,
                capability_fallbacks=fb_notes,
            )
            (dev_dir / "parsed_receipt.json").write_text(
                wave12.sanitize_text(
                    json.dumps({"record": rec, "parsed_logs": parsed}, indent=2),
                    user,
                    key,
                )
                + "\n",
                encoding="utf-8",
            )
            records.append(rec)

    return builds_meta, records


def build_summary(
    *,
    mode: str,
    resolved_slots: Sequence[Mapping[str, Any]],
    builds: Sequence[Mapping[str, Any]],
    records: Sequence[Mapping[str, Any]],
    catalog_source: Optional[str] = None,
    master_board_meta: Optional[Mapping[str, Any]] = None,
    android_board_meta: Optional[Mapping[str, Any]] = None,
    ios_board_meta: Optional[Mapping[str, Any]] = None,
) -> Dict[str, Any]:
    ts = dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    total = len(records)
    passing = sum(
        1 for r in records if str(r.get("session_status", "")).lower() == "passed"
    )
    zero_egress = sum(1 for r in records if r.get("zero_egress_verified"))
    all_tour = sum(1 for r in records if r.get("all_tour_screens_verified"))
    total_shots = sum(len(r.get("screenshot_paths") or []) for r in records)
    healthy_frames = sum(int(r.get("healthy_frames_count") or 0) for r in records)

    if mode == "live":
        all_ok = total > 0 and passing == total and zero_egress == total and all_tour == total
        trust_state = "live_real_device_verified" if all_ok else "live_partial_or_failed"
    else:
        trust_state = (
            "dry_run_catalog_resolved"
            if catalog_source and catalog_source != "offline_plan"
            else "dry_run_plan_only"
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
        "devices_zero_egress_verified": zero_egress,
        "devices_all_9_screens_verified": all_tour,
        "all_devices_zero_egress_verified": (total > 0 and zero_egress == total),
        "total_screenshots_pulled": total_shots,
        "total_healthy_frames_forensics_ok": healthy_frames,
        "master_contact_sheet": dict(master_board_meta) if master_board_meta else None,
        "android_contact_sheet": dict(android_board_meta) if android_board_meta else None,
        "ios_contact_sheet": dict(ios_board_meta) if ios_board_meta else None,
        "device_resolution": list(resolved_slots),
        "builds": list(builds),
        "devices": list(records),
    }


def render_report_markdown(summary: Mapping[str, Any]) -> str:
    tot = summary.get("devices_total")
    lines: List[str] = [
        "# Selfware Substrate App: Multi-Device 9-Screen BrowserStack Deep Visual Inspection Report",
        "",
        f"- **Schema:** `{summary.get('schema_version')}`",
        f"- **Mode / Trust State:** `{summary.get('mode')}` / `{summary.get('trust_state')}`",
        f"- **Timestamp (UTC):** `{summary.get('timestamp_utc')}`",
        f"- **Concurrency Cap:** `batch_size <= {summary.get('concurrency_limit')}`",
        f"- **Physical Devices Passing:** `{summary.get('devices_passing')}/{tot}`",
        f"- **All 9 Substrate Screens Verified:** `{summary.get('devices_all_9_screens_verified')}/{tot}`",
        f"- **Strict 0 B Cloud Egress Verified:** `{summary.get('devices_zero_egress_verified')}/{tot}`",
        f"- **Real-Device Frames Pulled / Healthy:** `{summary.get('total_screenshots_pulled')}` / `{summary.get('total_healthy_frames_forensics_ok')}`",
        "",
        "## Physical Real-Device Visual Matrix",
        "",
        "| Platform | Form | Device (`DG`) | Status | Screens | Dark/Light Delta | Healthy Frames | 0 B Egress | Build / Session |",
        "|---|---|---|---|---|---|---|---|---|",
    ]
    for rec in summary.get("devices") or []:
        plat = str(rec.get("platform") or "").upper()
        ff = str(rec.get("form_factor") or "phone")
        dev = str(rec.get("device_key") or "unknown")
        dg = str(rec.get("device_group") or "unknown")
        st = str(rec.get("session_status") or "unknown").upper()
        sc = int(rec.get("screens_verified_count") or 0)
        dld = float(rec.get("dark_light_luminance_delta") or 0.0)
        hf = f"{rec.get('healthy_frames_count', 0)}/{len(rec.get('screenshot_paths') or [])}"
        eg = "0 B PASS" if rec.get("zero_egress_verified") else f"{rec.get('ambient_egress_bytes')} B"
        bid = str(rec.get("build_id") or "-")[:10]
        sid = str(rec.get("session_id") or "-")[:10]
        lines.append(
            f"| {plat} | {ff} | {dev} (`{dg}`) | {st} | {sc}/9 | `+{dld:.3f}` | {hf} | {eg} | `{bid}` / `{sid}` |"
        )
    return "\n".join(lines) + "\n"


def parse_args(argv: Optional[Sequence[str]] = None) -> argparse.Namespace:
    p = argparse.ArgumentParser(
        description="BrowserStack Multi-Device Full-Substrate-App 9-Screen Deep Visual Tour."
    )
    p.add_argument("--dry-run", action="store_true")
    p.add_argument("--execute-ios", action="store_true")
    p.add_argument("--execute-android", action="store_true")
    p.add_argument("--execute-all", action="store_true")
    p.add_argument("--batch-size", type=int, default=MAX_CONCURRENT_SESSIONS)
    p.add_argument("--network-profile", type=str, default="airplane-mode")
    p.add_argument("--android-apk", type=pathlib.Path, default=DEFAULT_ANDROID_APK)
    p.add_argument("--android-test-apk", type=pathlib.Path, default=DEFAULT_ANDROID_TEST_APK)
    p.add_argument("--ios-ipa", type=pathlib.Path, default=DEFAULT_IOS_IPA)
    p.add_argument("--ios-runner-zip", type=pathlib.Path, default=DEFAULT_IOS_RUNNER_ZIP)
    p.add_argument("--output-dir", type=pathlib.Path, default=DEFAULT_OUTPUT_DIR)
    p.add_argument("--mcp-config", type=pathlib.Path, default=None)
    p.add_argument("--preserve-passing", action="store_true")
    p.add_argument("--slots", type=str, default="")
    return p.parse_args(argv)


def main(argv: Optional[Sequence[str]] = None) -> int:
    args = parse_args(argv)
    run_ios = bool(args.execute_ios or args.execute_all)
    run_android = bool(args.execute_android or args.execute_all)
    live = run_ios or run_android
    batch_size = clamp_batch_size(args.batch_size)
    args.output_dir.mkdir(parents=True, exist_ok=True)

    if not live:
        resolved = resolve_device_slots(TARGET_DEVICE_SLOTS, None, allow_unverified=True)
        records = [
            _build_tour_device_record(
                slot=sl,
                device_key=str(sl["resolved_device"]),
                build_id=None,
                session_id=None,
                dashboard_url=None,
                session_status="planned",
                tcs=[],
                parsed_logs={},
                screenshot_paths=[],
                applied_conditions={"networkProfile": args.network_profile},
            )
            for sl in resolved
        ]
        master_meta = render_9screen_visual_matrix(
            records,
            args.output_dir / "substrate_10device_9screen_master_matrix.png",
            mode="dry-run",
        )
        summary = build_summary(
            mode="dry-run",
            resolved_slots=resolved,
            builds=[],
            records=records,
            catalog_source="offline_plan",
            master_board_meta=master_meta,
        )
        (args.output_dir / "summary.json").write_text(
            json.dumps(summary, indent=2) + "\n", encoding="utf-8"
        )
        (args.output_dir / "report.md").write_text(
            render_report_markdown(summary), encoding="utf-8"
        )
        return 0

    cfg_paths = (args.mcp_config,) if args.mcp_config else DEFAULT_MCP_CONFIG_PATHS
    user, key = wave12.load_browserstack_credentials(cfg_paths, allow_mcp_fallback=True)
    catalog, catalog_source = wave9.fetch_devices_live(user, key)
    slot_filter = {s.strip() for s in str(args.slots or "").split(",") if s.strip()}
    selected_slots = [
        s
        for s in TARGET_DEVICE_SLOTS
        if ((s.platform == "ios" and run_ios) or (s.platform == "android" and run_android))
        and (not slot_filter or s.slot_id in slot_filter)
    ]

    def _passing_slots_for(fname: str) -> Set[str]:
        fp = args.output_dir / fname
        if not args.preserve_passing or not fp.is_file():
            return set()
        try:
            blob = json.loads(fp.read_text(encoding="utf-8"))
        except (OSError, ValueError):
            return set()
        return {
            str(r.get("slot_id"))
            for r in (blob.get("records") or [])
            if isinstance(r, dict)
            and r.get("slot_id")
            and str(r.get("session_status", "")).lower() == "passed"
            and r.get("zero_egress_verified")
            and r.get("all_tour_screens_verified")
        }

    if args.preserve_passing:
        skip_slots = _passing_slots_for("android_results.json") | _passing_slots_for("ios_results.json")
        selected_slots = [s for s in selected_slots if s.slot_id not in skip_slots]

    resolved = resolve_device_slots(selected_slots, catalog, allow_unverified=False)

    if run_android and any(s.get("platform") == "android" for s in resolved):
        claimed_and = {
            str(r["resolved_device"])
            for r in resolved
            if r.get("platform") == "android" and r.get("resolved_device")
        }
        extra_and = [
            d.device_key
            for d in catalog
            if d.platform == "android" and d.os_major >= 11 and not d.is_beta and d.device_key not in claimed_and
        ]
        b_and, r_and = execute_live_platform(
            platform="android",
            app_artifact=args.android_apk,
            test_artifact=args.android_test_apk,
            resolved_slots=resolved,
            output_dir=args.output_dir,
            user=user,
            key=key,
            batch_size=batch_size,
            network_profile=args.network_profile,
            extra_pool_devices=extra_and,
        )
        and_fp = args.output_dir / "android_results.json"
        existing_and = (
            json.loads(and_fp.read_text(encoding="utf-8"))
            if (args.preserve_passing and and_fp.is_file())
            else None
        )
        m_and_res, m_and_builds, m_and_recs = ifc.merge_platform_results(
            existing_and,
            [s for s in resolved if s.get("platform") == "android"],
            b_and,
            r_and,
            preserve_passing=args.preserve_passing,
        )
        and_fp.write_text(
            wave12.sanitize_text(
                json.dumps(
                    {
                        "platform": "android",
                        "resolved_slots": m_and_res,
                        "builds": m_and_builds,
                        "records": m_and_recs,
                    },
                    indent=2,
                ),
                user,
                key,
            )
            + "\n",
            encoding="utf-8",
        )

    if run_ios and any(s.get("platform") == "ios" for s in resolved):
        claimed_ios = {
            str(r["resolved_device"])
            for r in resolved
            if r.get("platform") == "ios" and r.get("resolved_device")
        }
        extra_ios = [
            d.device_key
            for d in catalog
            if d.platform == "ios" and d.os_major >= 16 and not d.is_beta and d.device_key not in claimed_ios
        ]
        b_ios, r_ios = execute_live_platform(
            platform="ios",
            app_artifact=args.ios_ipa,
            test_artifact=args.ios_runner_zip,
            resolved_slots=resolved,
            output_dir=args.output_dir,
            user=user,
            key=key,
            batch_size=batch_size,
            network_profile=args.network_profile,
            extra_pool_devices=extra_ios,
        )
        ios_fp = args.output_dir / "ios_results.json"
        existing_ios = (
            json.loads(ios_fp.read_text(encoding="utf-8"))
            if (args.preserve_passing and ios_fp.is_file())
            else None
        )
        m_ios_res, m_ios_builds, m_ios_recs = ifc.merge_platform_results(
            existing_ios,
            [s for s in resolved if s.get("platform") == "ios"],
            b_ios,
            r_ios,
            preserve_passing=args.preserve_passing,
        )
        ios_fp.write_text(
            wave12.sanitize_text(
                json.dumps(
                    {
                        "platform": "ios",
                        "resolved_slots": m_ios_res,
                        "builds": m_ios_builds,
                        "records": m_ios_recs,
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
    raw_records: List[Dict[str, Any]] = []
    for fname in ("android_results.json", "ios_results.json"):
        fp = args.output_dir / fname
        if fp.is_file():
            blob = json.loads(fp.read_text(encoding="utf-8"))
            merged_resolved.extend(blob.get("resolved_slots") or [])
            builds.extend(blob.get("builds") or [])
            raw_records.extend(blob.get("records") or [])
    if not merged_resolved:
        merged_resolved = list(resolved)

    # Deduplicate strictly by canonical `slot_id` (preferring passing verified records)
    by_slot: Dict[str, Dict[str, Any]] = {}
    for rec in raw_records:
        sid = str(rec.get("slot_id") or "")
        if not sid:
            continue
        prev = by_slot.get(sid)
        rec_ok = (
            str(rec.get("session_status", "")).lower() == "passed"
            and bool(rec.get("zero_egress_verified"))
            and bool(rec.get("all_tour_screens_verified"))
        )
        prev_ok = (
            prev is not None
            and str(prev.get("session_status", "")).lower() == "passed"
            and bool(prev.get("zero_egress_verified"))
            and bool(prev.get("all_tour_screens_verified"))
        )
        if prev is None or (rec_ok and not prev_ok) or (rec_ok == prev_ok):
            by_slot[sid] = rec
    slot_order = [s.slot_id for s in TARGET_DEVICE_SLOTS]
    records: List[Dict[str, Any]] = [by_slot[sid] for sid in slot_order if sid in by_slot]
    for sid, rec in by_slot.items():
        if sid not in slot_order:
            records.append(rec)

    and_recs = [r for r in records if r.get("platform") == "android"]
    ios_recs = [r for r in records if r.get("platform") == "ios"]

    master_meta = render_9screen_visual_matrix(
        records,
        args.output_dir / "substrate_10device_9screen_master_matrix.png",
        mode="live",
    )
    and_meta = (
        render_9screen_visual_matrix(
            and_recs,
            args.output_dir / "substrate_android_6device_visual_board.png",
            title="SELFWARE SUBSTRATE APP: ANDROID 6-DEVICE x 9-SCREEN VISUAL BOARD",
            mode="live",
        )
        if and_recs
        else None
    )
    ios_meta = (
        render_9screen_visual_matrix(
            ios_recs,
            args.output_dir / "substrate_ios_4device_visual_board.png",
            title="SELFWARE SUBSTRATE APP: IOS & IPADOS 4-DEVICE x 9-SCREEN VISUAL BOARD",
            mode="live",
        )
        if ios_recs
        else None
    )

    summary = build_summary(
        mode="live",
        resolved_slots=merged_resolved,
        builds=builds,
        records=records,
        catalog_source=catalog_source,
        master_board_meta=master_meta,
        android_board_meta=and_meta,
        ios_board_meta=ios_meta,
    )
    (args.output_dir / "summary.json").write_text(
        wave12.sanitize_text(json.dumps(summary, indent=2), user, key) + "\n",
        encoding="utf-8",
    )
    (args.output_dir / "report.md").write_text(
        wave12.sanitize_text(render_report_markdown(summary), user, key),
        encoding="utf-8",
    )
    print(
        f"[complete] trust_state={summary['trust_state']} "
        f"{summary['devices_passing']}/{summary['devices_total']} PASS | "
        f"frames={summary['total_screenshots_pulled']} | "
        f"0 B egress {summary['devices_zero_egress_verified']}/{summary['devices_total']}",
        flush=True,
    )
    return 0 if summary["trust_state"] == "live_real_device_verified" else 1


if __name__ == "__main__":
    raise SystemExit(main())
