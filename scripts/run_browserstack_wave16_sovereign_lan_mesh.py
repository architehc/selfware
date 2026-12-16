#!/usr/bin/env python3
"""BrowserStack Wave 16 Live Real-Device Verification & Visual Screenshot Runner:
Sovereign LAN P2P Mesh & Cross-Device Micro-Apps Studio (`SovereignLanMeshStudioKit`).

Executes across 4 diverse physical BrowserStack real devices (`2` Android + `2` iOS/iPadOS,
`MAX_CONCURRENT_SESSIONS = 2` so queue limits are never exceeded) and captures 6 named
crisp real-device screenshots per device (`24` real-device PNGs total) with strict `0 B`
cloud/WAN egress verification:
  - Android (`Wave16SovereignLanMeshInstrumentedTest`):
      1. `android_pixel9_pro_flagship`: `Google Pixel 9 Pro-15.0`
      2. `android_tab_a9_plus_folio`: `Samsung Galaxy Tab A9 Plus-14.0` (`>= 600dp` 2-col Folio)
  - iOS / iPadOS (`Wave16SovereignLanMeshRealDeviceUITests`):
      3. `ios_iphone16_pro_dynamic_island`: `iPhone 16 Pro-18` (Dynamic Island iOS 18 OLED)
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

SCHEMA_VERSION = "selfware-bs-wave16-sovereign-lan-mesh-studio/1.0"
SUITE_NAME = "browserstack_wave16_sovereign_lan_mesh"
RECEIPT_MARKER = "SELFWARE_WAVE16_RECEIPT:"
MASTER_BOARD_FILENAME = "wave16_lan_mesh_real_device_board.png"
MAX_CONCURRENT_SESSIONS = 2

DEFAULT_ANDROID_APK = wave12.DEFAULT_ANDROID_APK
DEFAULT_ANDROID_TEST_APK = wave12.DEFAULT_ANDROID_TEST_APK
DEFAULT_IOS_IPA = pathlib.Path("/tmp/sw-wave16-ios-pkg/SelfwareSubstrate-ios-arm64.ipa")
DEFAULT_IOS_RUNNER_ZIP = pathlib.Path(
    "/tmp/sw-wave16-ios-pkg/SelfwareSubstrateRealDeviceUITests-Runner.zip"
)
DEFAULT_OUTPUT_DIR = pathlib.Path(
    "/Users/ivo/.gemini/antigravity-cli/brain/90e50ec0-cd2a-463e-95e5-3560cbc1c639/"
    "browserstack_wave16_sovereign_lan_mesh"
)

ANDROID_TEST_CLASSES: Tuple[str, ...] = (
    "design.selfware.substrate.Wave16SovereignLanMeshInstrumentedTest",
)
IOS_ONLY_TESTING: Tuple[str, ...] = (
    "SelfwareSubstrateRealDeviceUITests/Wave16SovereignLanMeshRealDeviceUITests",
)

EXPECTED_WAVE16_MILESTONES: Tuple[str, ...] = (
    "01_mesh_pq_sas_pairing_day",
    "02_mesh_public_wan_blocked_day",
    "03_mesh_airlock_drop_quarantine_night",
    "04_mesh_duo_folio_crdt_board_night",
    "05_mesh_silicon_booster_42ms_fallback_day",
    "06_mesh_airgap_zero_egress_ledger_verified",
)

REQUIRED_WAVE16_ASSERTIONS: Tuple[str, ...] = (
    "mesh_pq_sas_pairing_day_verified",
    "mesh_public_wan_blocked_day_verified",
    "mesh_airlock_drop_quarantine_night_verified",
    "mesh_duo_folio_crdt_board_night_verified",
    "mesh_silicon_booster_42ms_fallback_day_verified",
    "mesh_airgap_zero_egress_ledger_verified",
)

WAVE16_SLOTS: Tuple[tour.TourDeviceSlot, ...] = (
    tour.TourDeviceSlot(
        slot_id="android_pixel9_pro_flagship",
        platform="android",
        device_group="dg7_android_flagship_vulkan",
        role="Google Pixel 9 Pro Android 15 OLED Flagship — Sovereign LAN P2P Mesh & Cross-Device Studio",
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
        role="iPhone 16 Pro iOS 18 Dynamic Island OLED — Sovereign LAN P2P Mesh & Cross-Device Studio",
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


def resolve_wave16_slots(
    slots: Sequence[tour.TourDeviceSlot],
    catalog: Optional[Sequence[wave9.CatalogDevice]],
    *,
    allow_unverified: bool = False,
) -> List[Dict[str, Any]]:
    """Resolve Wave 16 target device slots against BrowserStack's live catalog."""
    return tour.resolve_device_slots(slots, catalog, allow_unverified=allow_unverified)


def plan_wave16_batches(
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


def build_wave16_payload(
    *,
    platform: str,
    devices: Sequence[str],
    app_url: str,
    test_suite_url: str,
    network_profile: Optional[str] = "airplane-mode",
    batch_index: int = 1,
) -> Dict[str, Any]:
    """Construct BrowserStack Espresso v2 or XCUITest v2 payload for Wave 16."""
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
        "SELFWARE_QA_PROFILE": "wave16_sovereign_lan_mesh",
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
        "project": f"Selfware-v0.9.17-Wave16SovereignLanMesh-{plat.upper()}",
        "buildTag": f"wave16-sovereign-lan-mesh-{plat}-b{batch_index}",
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
    """Match a Wave 16 receipt strictly to its corresponding BrowserStack testcase."""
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
    if "sovereign_lan_mesh" in suite_raw or "wave16" in suite_raw:
        for tc in tcs:
            cand = str(tc.get("name") or tc.get("test") or "").strip().lower()
            if "test01" in cand or "sovereignlanmesh" in cand or "wave16" in cand:
                return tc

    return tcs[idx] if 0 <= idx < len(tcs) else tcs[-1]


def extract_wave16_named_frames(
    mp4_path: pathlib.Path,
    tcs: Sequence[Mapping[str, Any]],
    receipts: Sequence[Mapping[str, Any]],
    shots_dir: pathlib.Path,
    dur: float,
    *,
    crop_pillarbox: bool = True,
) -> List[pathlib.Path]:
    """Extract and pillarbox-crop all 6 named Wave 16 PNGs aligned by testcase & luminance."""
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
            with tempfile.TemporaryDirectory(prefix="sw_w16_align_") as td:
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

            with tempfile.TemporaryDirectory(prefix="sw_w16_pick_") as pick_td:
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


def parse_wave16_logs(
    log_texts: Sequence[str],
    *,
    require_tablet_folio_spread: bool = False,
) -> Dict[str, Any]:
    """Parse `SELFWARE_WAVE16_RECEIPT:` JSON lines and `TrafficStats UID TX delta` egress proofs."""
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

    flag_states: Dict[str, bool] = {flag: False for flag in REQUIRED_WAVE16_ASSERTIONS}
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

        for flag in REQUIRED_WAVE16_ASSERTIONS:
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
        for expected_ms in EXPECTED_WAVE16_MILESTONES:
            if expected_ms not in logged_set:
                violations.append(f"missing_milestone:{expected_ms}")
        if require_tablet_folio_spread and not tablet_spread:
            violations.append("tablet_missing_two_column_folio_spread")

    has_proof = bool(dedup_receipts) and (
        bool(egress_vals)
        or all(r.get("zero_egress_verified") is True for r in dedup_receipts)
    )
    ambient_egress = max(egress_vals) if egress_vals else (0 if has_proof else None)
    zero_ok = bool(has_proof and ambient_egress == 0 and not violations)
    all_assertions_ok = bool(dedup_receipts) and all(flag_states.values()) and not violations
    all_6_logged = all(m in logged_set for m in EXPECTED_WAVE16_MILESTONES)

    out: Dict[str, Any] = {
        "receipts": dedup_receipts,
        "receipts_count": len(dedup_receipts),
        "traffic_stats_deltas": traffic_deltas,
        "ambient_egress_bytes": ambient_egress,
        "zero_egress_verified": zero_ok,
        "all_wave16_assertions_verified": all_assertions_ok,
        "milestone_names": logged_milestones,
        "all_6_milestones_logged": all_6_logged,
        "tablet_two_column_folio_spread_detected": tablet_spread,
        "violations": violations,
    }
    out.update(flag_states)
    return out


def render_wave16_master_board(
    device_records: Sequence[Mapping[str, Any]],
    output_path: pathlib.Path,
    *,
    mode: str = "live",
    timestamp_utc: Optional[str] = None,
) -> Dict[str, Any]:
    """Compose pure-Python stdlib PNG master board showing 4 physical devices x 6 named frames."""
    ts = timestamp_utc or dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%d %H:%M UTC")
    cols_per_device = len(EXPECTED_WAVE16_MILESTONES)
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
        "SELFWARE WAVE 16 REAL-DEVICE BOARD: SOVEREIGN LAN P2P MESH & CROSS-DEVICE STUDIO (24 FRAMES)",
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
        f"FRAMES: {total_shots} | 0 B CLOUD/WAN EGRESS: {zero_cnt}/{len(device_records)} | {ts}"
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
        for col_idx, expected_name in enumerate(EXPECTED_WAVE16_MILESTONES):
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
                placeholder = "PLANNED" if mode != "live" else "MISSING"
                c.draw_text(
                    tx + 28,
                    ty + tile_h // 2,
                    placeholder,
                    muted if mode != "live" else rose,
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
        f"SCHEMA {SCHEMA_VERSION} | BATCH_SIZE <= {MAX_CONCURRENT_SESSIONS} | ML-KEM-768 + ML-DSA-65 | 0 B CLOUD/WAN EGRESS",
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


def build_wave16_summary(
    *,
    mode: str,
    batch_size: int,
    resolved_slots: Sequence[Mapping[str, Any]],
    builds: Sequence[Mapping[str, Any]],
    records: Sequence[Mapping[str, Any]],
    catalog_source: Optional[str] = None,
    master_board_meta: Optional[Mapping[str, Any]] = None,
) -> Dict[str, Any]:
    """Assemble `summary.json` with strict `all_devices_zero_egress_verified` and tablet Folio accounting."""
    ts = dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    total = len(records)
    passing = sum(
        1 for r in records if str(r.get("session_status", "")).lower() == "passed"
    )
    zero_eg = sum(1 for r in records if r.get("zero_egress_verified") is True)
    full_6_frames = sum(
        1
        for r in records
        if int(r.get("named_wave16_frames_count") or 0) == len(EXPECTED_WAVE16_MILESTONES)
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

    if mode == "live":
        all_ok = (
            total > 0
            and passing == total
            and zero_eg == total
            and full_6_frames == total
            and all_tablets_spread_ok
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
        "expected_milestones_per_device": list(EXPECTED_WAVE16_MILESTONES),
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
        "master_contact_sheet": dict(master_board_meta) if master_board_meta else None,
        "device_resolution": list(resolved_slots),
        "builds": list(builds),
        "devices": list(records),
    }


def render_wave16_report_markdown(summary: Mapping[str, Any]) -> str:
    """Render structured `report.md` summarizing all 4 real devices and 24 named frames."""
    tot = summary.get("devices_total", 0)
    tab_tot = summary.get("tablets_total", 0)
    tab_ok = summary.get("tablets_two_column_folio_spread_verified", 0)
    lines: List[str] = [
        "# Wave 16 Live Physical-Device BrowserStack Verification Report",
        "",
        "## Sovereign LAN P2P Mesh & Cross-Device Micro-Apps Studio (`SovereignLanMeshStudioKit`)",
        "",
        f"- **Schema Version:** `{summary.get('schema_version')}`",
        f"- **Mode / Trust State:** `{summary.get('mode')}` / `{summary.get('trust_state')}`",
        f"- **Timestamp (UTC):** `{summary.get('timestamp_utc')}`",
        f"- **Concurrency Cap:** `batch_size <= {summary.get('concurrency_limit')}` (`MAX_CONCURRENT_SESSIONS = 2`)",
        f"- **Physical Devices Passing:** `{summary.get('devices_passing')}/{tot}`",
        f"- **Devices Zero Egress Verified (`0 B` Cloud/WAN TX):** `{summary.get('devices_zero_egress_verified')}/{tot}` (`all_devices_zero_egress_verified = {summary.get('all_devices_zero_egress_verified')}`)",
        f"- **Tablets 2-Column Folio Spread Verified:** `{tab_ok}/{tab_tot}` (`all_tablets_two_column_folio_spread_verified = {summary.get('all_tablets_two_column_folio_spread_verified')}`)",
        f"- **Devices With All 6 Named Frames:** `{summary.get('devices_all_6_frames_captured')}/{tot}`",
        f"- **Total Real-Device Screenshots Pulled / Healthy:** `{summary.get('total_screenshots_pulled')}` / `{summary.get('total_healthy_frames')}`",
        "",
        "## Physical Real-Device Verification Matrix (`4` Devices x `6` Frames = `24` PNGs)",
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
        n_named = int(rec.get("named_wave16_frames_count") or 0)
        n_healthy = int(rec.get("healthy_frames_count") or 0)
        spread = (
            "YES"
            if rec.get("tablet_two_column_folio_spread_detected")
            else ("N/A (Phone)" if ff == "phone" else "NO")
        )
        eg = "0 B VERIFIED" if rec.get("zero_egress_verified") else "UNVERIFIED"
        bid = str(rec.get("build_id") or "-")[:10]
        sid = str(rec.get("session_id") or "-")[:10]
        lines.append(
            f"| `{slot_id}` | {plat} | {ff} | `{dev}` | **{st}** | `{n_named}/6` | `{n_healthy}/6` | {spread} | `{eg}` | `{bid}` / `{sid}` |"
        )

    lines.extend(
        [
            "",
            "## 6 Canonical Interactive Scenarios & Named Screenshots Captured Per Device",
            "",
            "1. `01_mesh_pq_sas_pairing_day`: Sovereign LAN Mesh Studio (`sovereign_lan_mesh_studio_sheet`) — `ML-KEM-768 + ML-DSA-65` mutual pairing (`192.168.12.14` <-> `192.168.12.21`) & 6-word horological SAS seal (`ASTROLABE · VELLUM · CHRONO · BRASS · PINION · QUARTZ`) in Kaleido Archival Day (`#F4EFE4`).",
            "2. `02_mesh_public_wan_blocked_day`: Tap `mesh_btn_simulate_wan_block` — public WAN `8.8.8.8` socket probe clamped fail-closed (`DENIED · PUBLIC WAN FORBIDDEN · 0 B EGRESS`).",
            "3. `03_mesh_airlock_drop_quarantine_night`: Live 1-tap switch (`mesh_studio_day_night_toggle`) to Nocturne Intaglio Night (`#101210`) & `mesh_tab_airlock_drop` — `<UNTRUSTED_LAN_PEER_PAYLOAD>` Simplex quarantine (`TOOLS DISARMED`) & sanitized plain-text drop accepted.",
            "4. `04_mesh_duo_folio_crdt_board_night`: Switch to `mesh_tab_duo_crdt` in Nocturne Night — `Phone 1-Thumb Palette <-> 13\" Folio Canvas`, `L3_BURNABLE NON-REPLICATED (0 B)`, and conflict-free HLC CRDT merge (`HLC t=1765865400.004 -> HLC t=1765865400.005`).",
            "5. `05_mesh_silicon_booster_42ms_fallback_day`: Live 1-tap return to Kaleido Archival Day & `mesh_tab_silicon_booster` — `9.4 -> 39.8 tok/s` `Ouro-1.4B L=4` LAN offload (`DH2 gsq_q4_0` 4-bit KV, `swpass-v1`) & `mesh_btn_simulate_wifi_drop` verifying `42 ms < 150 ms` zero-loss local fallback to `FunctionGemma-270M + 21-LoRA Safe-Soup`.",
            "6. `06_mesh_airgap_zero_egress_ledger_verified`: Studio dismissed (`mesh_studio_close_btn`) — root Sovereign Air-Gap `PrivacyLedger` (`0 B CLOUD`, `ambient_egress_bytes == 0`, `touch_target_violations_count == 0`, `clipped_elements_count == 0`, and `tablet_two_column_folio_spread_detected == true` on both tablets).",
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
    batches = plan_wave16_batches(resolved_slots, plat, batch_size=batch_size)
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
            payload = build_wave16_payload(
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
            raise RuntimeError(f"Failed to start BrowserStack {plat} Wave 16 build for {devs}")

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
            is_tablet_slot = str(slot.get("form_factor") or "").lower() == "tablet"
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
            parsed = parse_wave16_logs(
                log_texts,
                require_tablet_folio_spread=is_tablet_slot,
            )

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
                            extract_wave16_named_frames(
                                mp4_path,
                                tcs,
                                recs_m,
                                shots_dir,
                                dur,
                                crop_pillarbox=(plat == "android"),
                            )
                        )

            expected_set = {m.lower() for m in EXPECTED_WAVE16_MILESTONES}
            named_count = sum(1 for p in pulled_shots if p.stem.lower() in expected_set)
            audits = [tour.analyze_frame_visual_health(p) for p in pulled_shots if p.is_file()]
            healthy_count = sum(1 for a in audits if a.get("non_blank_healthy"))

            violations = list(parsed["violations"])
            if named_count < len(EXPECTED_WAVE16_MILESTONES):
                violations.append(
                    f"captured_named_frames={named_count}_expected_{len(EXPECTED_WAVE16_MILESTONES)}"
                )
            if (
                not parsed["zero_egress_verified"]
                or not parsed["all_wave16_assertions_verified"]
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
                "all_wave16_assertions_verified": parsed["all_wave16_assertions_verified"],
                "tablet_two_column_folio_spread_detected": parsed[
                    "tablet_two_column_folio_spread_detected"
                ],
                "ambient_egress_bytes": parsed["ambient_egress_bytes"],
                "named_wave16_frames_count": named_count,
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
    run_all = bool(args.live or args.execute_all)
    run_android = bool(args.execute_android or run_all)
    run_ios = bool(args.execute_ios or run_all)
    slot_filter = {s.strip() for s in str(args.slots or "").split(",") if s.strip()}

    if args.dry_run or not (run_android or run_ios):
        selected_dry = [
            s for s in WAVE16_SLOTS if not slot_filter or s.slot_id in slot_filter
        ]
        resolved_dry = resolve_wave16_slots(selected_dry, None, allow_unverified=True)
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
                "named_wave16_frames_count": 0,
                "healthy_frames_count": 0,
                "screenshot_paths": [],
            }
            for r in resolved_dry
        ]
        board_meta = render_wave16_master_board(
            dry_records,
            args.output_dir / MASTER_BOARD_FILENAME,
            mode="dry_run",
        )
        summary = build_wave16_summary(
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
            render_wave16_report_markdown(summary) + "\n",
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
                is_tab = str(rec.get("form_factor") or "").lower() == "tablet"
                tab_ok = (not is_tab) or (rec.get("tablet_two_column_folio_spread_detected") is True)
                if (
                    isinstance(rec, dict)
                    and rec.get("slot_id")
                    and rec.get("session_status") == "passed"
                    and rec.get("zero_egress_verified") is True
                    and rec.get("all_wave16_assertions_verified") is True
                    and tab_ok
                    and int(rec.get("named_wave16_frames_count") or 0)
                    == len(EXPECTED_WAVE16_MILESTONES)
                ):
                    existing_records[str(rec["slot_id"])] = rec
        except (OSError, ValueError):
            pass

    selected = [
        s
        for s in WAVE16_SLOTS
        if ((s.platform == "android" and run_android) or (s.platform == "ios" and run_ios))
        and (not slot_filter or s.slot_id in slot_filter)
        and s.slot_id not in existing_records
    ]
    resolved = (
        resolve_wave16_slots(selected, catalog, allow_unverified=False) if selected else []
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
        merged_by_slot[s.slot_id] for s in WAVE16_SLOTS if s.slot_id in merged_by_slot
    ]

    merged_res_by_slot = dict(existing_resolutions)
    for res_row in resolved:
        merged_res_by_slot[str(res_row["slot_id"])] = dict(res_row)
    ordered_res = [
        merged_res_by_slot[s.slot_id]
        for s in WAVE16_SLOTS
        if s.slot_id in merged_res_by_slot
    ]

    board_meta = render_wave16_master_board(
        ordered_recs,
        args.output_dir / MASTER_BOARD_FILENAME,
        mode="live",
    )
    summary = build_wave16_summary(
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
    sanitized_report = wave12.sanitize_text(render_wave16_report_markdown(summary), user, key)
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
