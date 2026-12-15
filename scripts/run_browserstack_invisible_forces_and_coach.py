#!/usr/bin/env python3
"""BrowserStack Live Real-Device Verification for Invisible Forces & Smart Coach (M6).

Executes live real-device E2E verification across physical Android (Espresso v2)
and iOS (XCUITest v2) devices on BrowserStack App Automate with `batch_size <= 2`:
  - Android: `design.selfware.substrate.InvisibleForcesAndCoachInstrumentedTest`
  - iOS:     `SelfwareSubstrateRealDeviceUITests/InvisibleForcesAndCoachRealDeviceUITests`
  - Real-world conditions: `networkProfile` (`airplane-mode` -> `no-network` on iOS,
    plus 2G-5G throttling), `gpsLocation`, `enableBiometric`, `applePay`, SIM/carrier
    and low-battery guard flags.
  - Parses `SELFWARE_INVISIBLE_FORCES_RECEIPT:{...}` and `TrafficStats UID TX delta=0 B`.
  - Pulls device logs, screenshots, and video milestone frames, and composes a pure-Python
    stdlib PNG contact sheet, `summary.json`, and `report.md` with honest `trust_state`.

100% Python 3.9+ standard-library only (bare `--without-pip` venv compatible).
Strict credential hygiene: loads credentials strictly in-memory (`env` ->
`~/.gemini/antigravity-cli/mcp_config.json` -> `~/.gemini/config/mcp_config.json`),
never prints or persists secrets, and redacts all logs/JSON/Markdown artifacts.
"""

from __future__ import annotations

import argparse
from dataclasses import dataclass
import datetime as dt
import hashlib
import json
import os
import pathlib
import re
import subprocess
import sys
import tempfile
import time
from typing import Any, Dict, List, Mapping, Optional, Sequence, Set, Tuple

SCRIPT_DIR = pathlib.Path(__file__).resolve().parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

import run_browserstack_realworld_conditions as rw  # noqa: E402
import run_browserstack_wave9_visual_craft as wave9  # noqa: E402

SCHEMA_VERSION = "selfware-bs-invisible-forces-and-coach/1.0"
SUITE_NAME = "browserstack_invisible_forces_and_coach"
RECEIPT_MARKER = "SELFWARE_INVISIBLE_FORCES_RECEIPT:"
MAX_CONCURRENT_SESSIONS = 2

ESPRESSO_API = wave9.ESPRESSO_API
XCUITEST_API = wave9.XCUITEST_API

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
DEFAULT_IOS_IPA = pathlib.Path(
    "/tmp/sw-usecases-ios-pkg/SelfwareSubstrate-ios-arm64.ipa"
)
DEFAULT_IOS_RUNNER_ZIP = pathlib.Path(
    "/tmp/sw-usecases-ios-pkg/SelfwareSubstrateRealDeviceUITests-Runner.zip"
)
DEFAULT_OUTPUT_DIR = pathlib.Path(
    "/Users/ivo/.gemini/antigravity-cli/brain/90e50ec0-cd2a-463e-95e5-3560cbc1c639/"
    "browserstack_invisible_forces_and_coach"
)

ANDROID_TEST_CLASSES: Tuple[str, ...] = (
    "design.selfware.substrate.InvisibleForcesAndCoachInstrumentedTest",
)
IOS_ONLY_TESTING: Tuple[str, ...] = (
    "SelfwareSubstrateRealDeviceUITests/InvisibleForcesAndCoachRealDeviceUITests",
)


@dataclass(frozen=True)
class InvisibleForcesDeviceSlot:
    slot_id: str
    platform: str
    role: str
    form_factor: str
    preferred: str
    fallbacks: Tuple[str, ...] = ()
    min_os_major: int = 12


TARGET_DEVICE_SLOTS: Tuple[InvisibleForcesDeviceSlot, ...] = (
    InvisibleForcesDeviceSlot(
        slot_id="android_pixel_flagship",
        platform="android",
        role="Google Pixel flagship — RF RX-only, 16k/48k Nyquist, BLE/OCR quarantine & Smart Coach",
        form_factor="phone",
        preferred="Google Pixel 9 Pro-15.0",
        fallbacks=(
            "Google Pixel 10 Pro-16.0",
            "Google Pixel 9-15.0",
            "Google Pixel 8 Pro-14.0",
            "Samsung Galaxy S24-14.0",
        ),
        min_os_major=13,
    ),
    InvisibleForcesDeviceSlot(
        slot_id="android_samsung_flagship",
        platform="android",
        role="Samsung Galaxy flagship — OneUI Compose margins, Biometric/SIM/Battery strip & 0 B egress",
        form_factor="phone",
        preferred="Samsung Galaxy S25 Ultra-15.0",
        fallbacks=(
            "Samsung Galaxy S24 Ultra-14.0",
            "Samsung Galaxy S24-14.0",
            "OnePlus 12R-14.0",
            "Samsung Galaxy S23-13.0",
        ),
        min_os_major=13,
    ),
    InvisibleForcesDeviceSlot(
        slot_id="ios_iphone_flagship",
        platform="ios",
        role="iPhone flagship — PassKit Apple Pay air-gap guard, RF/Nyquist/Quarantine & Smart Coach",
        form_factor="phone",
        preferred="iPhone 16 Pro-18",
        fallbacks=(
            "iPhone 15 Pro-17",
            "iPhone 16-18",
            "iPhone 15-17",
            "iPhone 16 Pro Max-18",
        ),
        min_os_major=17,
    ),
    InvisibleForcesDeviceSlot(
        slot_id="ios_iphone_compact",
        platform="ios",
        role="Compact iPhone — Safe-area, HIG >=44pt touch targets, no-network & Undo/L3_BURNABLE",
        form_factor="phone",
        preferred="iPhone 16e-18",
        fallbacks=(
            "iPhone 16e-18.3",
            "iPhone 16-18",
            "iPhone 15-17",
            "iPhone 14-16",
        ),
        min_os_major=16,
    ),
)


# ---------------------------------------------------------------------------
# Credential Hygiene & Concurrency Helpers
# ---------------------------------------------------------------------------


def load_browserstack_credentials(
    mcp_config_paths: Sequence[pathlib.Path] = DEFAULT_MCP_CONFIG_PATHS,
    *,
    allow_mcp_fallback: bool = True,
) -> Tuple[str, str]:
    """Load BrowserStack credentials strictly in-memory (env first, then mcp_config.json)."""
    return rw.load_browserstack_credentials(
        mcp_config_paths=mcp_config_paths,
        allow_mcp_fallback=allow_mcp_fallback,
    )


def sanitize_text(
    text: str,
    user: str = "",
    key: str = "",
    extra_secrets: Sequence[str] = (),
) -> str:
    """Redact credentials, Basic/Bearer tokens, and presigned URL signatures."""
    return rw.sanitize_text(text, user=user, key=key, extra_secrets=extra_secrets)


def clamp_batch_size(batch_size: int) -> int:
    """Enforce BrowserStack concurrency safety (`batch_size <= 2`)."""
    return max(1, min(int(batch_size), MAX_CONCURRENT_SESSIONS))


def resolve_device_slots(
    slots: Sequence[InvisibleForcesDeviceSlot],
    catalog: Optional[Sequence[wave9.CatalogDevice]],
    *,
    allow_unverified: bool = False,
) -> List[Dict[str, Any]]:
    """Resolve target slots against a BrowserStack catalog or emit planned slots."""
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
    return wave9.resolve_device_slots(
        w9_slots, catalog, allow_unverified=allow_unverified
    )


def plan_execution_batches(
    resolved_slots: Sequence[Mapping[str, Any]],
    platform: str,
    batch_size: int = MAX_CONCURRENT_SESSIONS,
) -> List[List[Mapping[str, Any]]]:
    """Group resolved devices into batches strictly capped at `batch_size <= 2`."""
    step = clamp_batch_size(batch_size)
    runnable = [
        s
        for s in resolved_slots
        if s.get("platform") == platform and s.get("resolved_device")
    ]
    return [runnable[i : i + step] for i in range(0, len(runnable), step)]


# ---------------------------------------------------------------------------
# App Automate Payload Builder (With Real-World Conditions)
# ---------------------------------------------------------------------------


def build_invisible_forces_build_payload(
    *,
    platform: str,
    devices: Sequence[str],
    app_url: str = "bs://<app_id>",
    test_suite_url: str = "bs://<test_suite_id>",
    network_profile: str = "airplane-mode",
    gps_location: str = rw.DEFAULT_GEOFENCE_COORDINATES["geofence_enter_home"],
    enable_biometric: bool = True,
    enable_camera_injection: bool = False,
    enable_apple_pay: bool = True,
    sim_carrier: str = "no-sim",
    low_battery_pct: int = 15,
    batch_index: int = 1,
) -> Dict[str, Any]:
    """Build BrowserStack Espresso v2 or XCUITest v2 payload for Invisible Forces & Coach."""
    plat = platform.strip().lower()
    if plat not in ("android", "ios"):
        raise ValueError(f"Unsupported platform: {platform}")
    capped_devices = list(devices)[:MAX_CONCURRENT_SESSIONS]
    if not capped_devices:
        raise ValueError(f"At least one {plat} device is required.")

    if network_profile not in rw.ALL_ALLOWED_NETWORK_PROFILES:
        raise ValueError(
            f"Unsupported network_profile '{network_profile}'. "
            f"Allowed: {rw.ALL_ALLOWED_NETWORK_PROFILES}"
        )
    resolved_net = rw.normalize_network_profile_for_platform(network_profile, plat)
    normalized_gps = rw.validate_gps_location(gps_location)
    battery_pct = max(1, min(100, int(low_battery_pct)))

    env_params: Dict[str, str] = {
        "SELFWARE_QA_PROFILE": "invisible_forces_and_coach",
        "SELFWARE_NETWORK_PROFILE": resolved_net,
        "SELFWARE_GPS_LOCATION": normalized_gps,
        "SELFWARE_SIM_CARRIER": sim_carrier,
        "SELFWARE_LOW_BATTERY_PCT": str(battery_pct),
        "SELFWARE_REQUIRE_ZERO_EGRESS": "1",
    }
    if plat == "ios":
        env_params["SELFWARE_SIM_SHEET"] = "invisible_forces_coach"
        env_params["SELFWARE_APPLE_PAY_AIRGAP_GUARD"] = "1" if enable_apple_pay else "0"

    payload: Dict[str, Any] = {
        "app": app_url,
        "testSuite": test_suite_url,
        "devices": capped_devices,
        "deviceLogs": True,
        "video": True,
        "networkLogs": False,
        "networkProfile": resolved_net,
        "gpsLocation": normalized_gps,
        "project": f"Selfware-v0.9.17-InvisibleForcesCoach-{plat.upper()}",
        "buildTag": f"if-coach-{plat}-b{batch_index}",
    }
    if enable_biometric:
        payload["enableBiometric"] = True
    if enable_camera_injection:
        payload["enableCameraImageInjection"] = True

    if plat == "android":
        payload["class"] = list(ANDROID_TEST_CLASSES)
        payload["instrumentationParameters"] = env_params
    else:
        payload["only-testing"] = list(IOS_ONLY_TESTING)
        payload["environmentVariables"] = env_params
        if enable_apple_pay:
            payload["applePay"] = True

    return payload


# ---------------------------------------------------------------------------
# Receipt & Log Verification
# ---------------------------------------------------------------------------


def parse_invisible_forces_logs(
    log_texts: Sequence[str],
    *,
    platform: Optional[str] = None,
) -> Dict[str, Any]:
    """Parse `SELFWARE_INVISIBLE_FORCES_RECEIPT` and `TrafficStats UID TX delta` logs."""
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

    for r in dedup_receipts:
        for k in ("ambient_egress_bytes", "cloud_egress_bytes"):
            val = r.get(k)
            if isinstance(val, int) and not isinstance(val, bool):
                egress_values.append(val)
                if val > 0:
                    violations.append(f"Non-zero {k}={val} in {RECEIPT_MARKER}")

        if r.get("zero_egress_verified") is False:
            violations.append("Receipt reported zero_egress_verified=false")

        # Check Android receipt assertions
        plat_r = str(r.get("platform") or platform or "").lower()
        if plat_r == "android":
            for flag in (
                "rf_tx_refusal_verified",
                "nyquist_16k_vs_48k_verified",
                "ble_wifi_ocr_quarantine_verified",
                "smart_coach_snooze_undo_burn_verified",
            ):
                if flag in r and not r[flag]:
                    violations.append(f"Android assertion failed: {flag}=false")
            if int(r.get("touch_target_violations_count") or 0) > 0:
                violations.append(
                    f"Android touch_target_violations_count={r.get('touch_target_violations_count')}"
                )
            if int(r.get("clipped_elements_count") or 0) > 0:
                violations.append(
                    f"Android clipped_elements_count={r.get('clipped_elements_count')}"
                )
        elif plat_r == "ios":
            assertions = r.get("assertions")
            if isinstance(assertions, dict):
                for flag in (
                    "rf_tx_fail_closed_verified",
                    "nyquist_honesty_verified",
                    "quarantine_fences_verified",
                    "smart_coach_undo_verified",
                    "apple_pay_airgap_guard_verified",
                    "zero_cloud_egress",
                ):
                    if flag in assertions and not assertions[flag]:
                        violations.append(f"iOS assertion failed: {flag}=false")
                if int(assertions.get("touch_target_violations_count") or 0) > 0:
                    violations.append(
                        f"iOS touch_target_violations_count={assertions.get('touch_target_violations_count')}"
                    )
                if int(assertions.get("clipped_elements_count") or 0) > 0:
                    violations.append(
                        f"iOS clipped_elements_count={assertions.get('clipped_elements_count')}"
                    )

    has_egress_proof = bool(egress_values) and bool(dedup_receipts)
    max_egress = max(egress_values) if egress_values else None
    zero_egress_verified = (
        has_egress_proof and max_egress == 0 and len(violations) == 0
    )

    return {
        "receipts": dedup_receipts,
        "receipts_count": len(dedup_receipts),
        "traffic_stats_deltas": traffic_deltas,
        "ambient_egress_bytes": max_egress,
        "has_egress_proof": has_egress_proof,
        "zero_egress_verified": zero_egress_verified,
        "violations": violations,
    }


# ---------------------------------------------------------------------------
# Pure-Python Contact Sheet PNG Composer (Zero Pillow/PIL)
# ---------------------------------------------------------------------------


def render_invisible_forces_contact_sheet(
    device_records: Sequence[Mapping[str, Any]],
    output_path: pathlib.Path,
    *,
    mode: str = "live",
    timestamp_utc: Optional[str] = None,
) -> Dict[str, Any]:
    """Compose a pure-Python stdlib PNG contact sheet for Invisible Forces & Smart Coach."""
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

    c = wave9._Canvas(width, height, bg)
    c.fill_rect(margin_x, 18, width - margin_x, 96, panel)
    c.stroke_rect(margin_x, 18, width - margin_x, 96, border, t=1)
    c.draw_text(
        margin_x + 18,
        30,
        "SELFWARE INVISIBLE FORCES & SMART COACH REAL-DEVICE CONTACT SHEET",
        fg,
        scale=2,
        max_px=width - 100,
    )
    pass_cnt = sum(
        1
        for r in device_records
        if str(r.get("session_status", "")).lower() == "passed"
    )
    zero_cnt = sum(1 for r in device_records if r.get("zero_egress_verified"))
    sub = (
        f"MODE: {mode.upper()} | {pass_cnt}/{len(device_records)} PASS | "
        f"0 B EGRESS {zero_cnt}/{len(device_records)} | {ts}"
    )
    c.draw_text(
        margin_x + 18,
        62,
        sub,
        green if (device_records and pass_cnt == len(device_records) and zero_cnt == len(device_records)) else amber,
        scale=2,
        max_px=width - 100,
    )

    preferred_order = (
        "01_invisible_forces_rf",
        "02_invisible_forces_nyquist",
        "03_invisible_forces_ble",
        "04_invisible_forces_smart_coach",
        "05_invisible_forces_apple_pay",
        "06_invisible_forces_launch_arg",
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
        c.draw_text(
            width - margin_x - 360,
            ry + 14,
            f"{st} {tc_p}/{tc_t} | {eg_txt}",
            st_col,
            scale=2,
            max_px=344,
        )

        shots = [
            pathlib.Path(p)
            for p in (rec.get("screenshot_paths") or [])
            if pathlib.Path(p).is_file()
        ]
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
                    decoded = wave9.crop_black_pillarbox(
                        wave9.decode_png_bytes(sp.read_bytes())
                    )
                    scale_fit = min(
                        (tile_w - 8) / decoded.width,
                        (tile_h - 8) / decoded.height,
                    )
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
                        scale=2,
                        max_px=tile_w - 24,
                    )
                c.draw_text(
                    tx + 6,
                    ty + tile_h + 10,
                    sp.stem,
                    muted,
                    scale=1,
                    max_px=tile_w - 12,
                )
            else:
                c.draw_text(
                    tx + 18,
                    ty + tile_h // 2,
                    "PENDING" if mode != "live" else "NO FRAME",
                    muted,
                    scale=2,
                    max_px=tile_w - 36,
                )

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
    w_chk, h_chk = wave9.inspect_png_header(png_bytes)
    return {
        "path": str(output_path),
        "width": w_chk,
        "height": h_chk,
        "size_bytes": len(png_bytes),
        "sha256": hashlib.sha256(png_bytes).hexdigest(),
    }


# ---------------------------------------------------------------------------
# Live BrowserStack Execution (batch_size <= 2, Real-World Conditions)
# ---------------------------------------------------------------------------


def _extract_evenly_spaced_video_frames(
    mp4_path: pathlib.Path,
    tcs: Sequence[Mapping[str, Any]],
    shots_dir: pathlib.Path,
    dur: float,
    *,
    num_frames: int = 4,
) -> List[pathlib.Path]:
    """Fallback frame extraction when a receipt does not carry explicit video milestones."""
    if dur <= 0.5:
        return []
    t_start = 1.0
    t_end = max(t_start + 0.5, dur - 0.5)
    for tc in tcs:
        frag = wave9._parse_video_fragment(str(tc.get("video") or ""))
        if frag:
            t_start = max(0.4, frag[0] + 0.5)
            t_end = min(dur - 0.3, max(t_start + 1.0, frag[1] - 0.3))
            break
    span = max(0.5, t_end - t_start)
    out: List[pathlib.Path] = []
    for idx in range(num_frames):
        frac = (idx + 0.5) / float(num_frames)
        ts = min(max(0.4, t_start + frac * span), max(0.4, dur - 0.25))
        out_p = shots_dir / f"{idx + 1:02d}_invisible_forces_frame.png"
        if wave9._extract_video_frame(mp4_path, ts, out_p):
            out.append(out_p)
    return out


def _launch_build_with_condition_fallback(
    *,
    api_base: str,
    plat: str,
    batch_devs: Sequence[str],
    remaining_pool: List[str],
    app_url: str,
    suite_url: str,
    network_profile: str,
    gps_location: str,
    enable_biometric: bool,
    enable_apple_pay: bool,
    sim_carrier: str,
    low_battery_pct: int,
    batch_index: int,
    user: str,
    key: str,
) -> Tuple[int, str, Dict[str, Any], List[str]]:
    """Launch a BrowserStack build while gracefully normalizing/degrading unsupported device conditions."""
    fallback_notes: List[str] = []
    cur_devs = list(batch_devs)
    cur_net: Optional[str] = network_profile
    cur_gps: Optional[str] = gps_location
    cur_bio = enable_biometric
    cur_apple_pay = enable_apple_pay
    device_swaps = 0

    for _attempt in range(10):
        payload = build_invisible_forces_build_payload(
            platform=plat,
            devices=cur_devs,
            app_url=app_url,
            test_suite_url=suite_url,
            network_profile=cur_net or "no-network",
            gps_location=cur_gps or rw.DEFAULT_GEOFENCE_COORDINATES["geofence_enter_home"],
            enable_biometric=cur_bio,
            enable_apple_pay=cur_apple_pay,
            sim_carrier=sim_carrier,
            low_battery_pct=low_battery_pct,
            batch_index=batch_index,
        )
        if cur_net is None:
            payload.pop("networkProfile", None)
        if cur_gps is None:
            payload.pop("gpsLocation", None)

        code, body = wave9._curl_call(
            "POST", f"{api_base}/build", user, key, json_body=payload, timeout=120
        )
        resp = json.loads(body) if body.strip() else {}
        if code in (200, 201) and resp.get("build_id"):
            return code, body, payload, fallback_notes

        low_body = body.lower()
        clean_err = sanitize_text(body, user, key).replace("\n", " ")[:180]

        # 1. Invalid or unsupported airplane-mode -> normalize to no-network first
        if code == 422 and cur_net == "airplane-mode" and (
            "invalid_network_profile" in low_body or "networkprofile" in low_body or "feature_not_supported" in low_body
        ):
            fallback_notes.append(f"networkProfile:airplane-mode->no-network ({clean_err})")
            cur_net = "no-network"
            continue

        # 2. Degrade optional plan/device-gated capabilities before swapping out target devices
        if code in (400, 422) and cur_apple_pay and (
            "applepay" in low_body or "apple_pay" in low_body or "feature" in low_body or "invalid" in low_body
        ):
            fallback_notes.append(f"applePay_not_supported ({clean_err})")
            cur_apple_pay = False
            continue

        if code in (400, 422) and cur_bio and (
            "biometric" in low_body or "feature_not_supported" in low_body or "feature_not_available" in low_body
        ):
            fallback_notes.append(f"enableBiometric_not_supported ({clean_err})")
            cur_bio = False
            continue

        # 3. Allow at most 2 device substitutions for remaining feature_not_supported
        if code == 422 and "feature_not_supported" in low_body and remaining_pool and device_swaps < 2:
            bad_devs = [
                d for d in cur_devs if d.rsplit("-", 1)[0].lower() in low_body
            ]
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

        # 4. Drop networkProfile / gpsLocation if device/plan still rejects them
        if code in (400, 422) and (cur_net is not None or cur_gps is not None):
            fallback_notes.append(f"dropped_networkProfile_gpsLocation ({clean_err})")
            cur_net = None
            cur_gps = None
            continue

        return code, body, payload, fallback_notes

    return 422, '{"error":"exhausted_capability_fallbacks"}', {}, fallback_notes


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
    applied_conditions: Mapping[str, Any],
    capability_fallbacks: Sequence[str] = (),
) -> Dict[str, Any]:
    receipts = list(parsed_logs.get("receipts") or [])
    tc_rows: List[Dict[str, Any]] = []
    tc_pass = 0
    for tc in tcs:
        nm = str(tc.get("name") or tc.get("test") or "unknown")
        cls_nm = str(tc.get("class") or "")
        st = str(tc.get("status") or "unknown").lower()
        if st == "passed":
            tc_pass += 1
        tc_rows.append({"class": cls_nm, "name": nm, "status": st})

    shot_audits: List[Dict[str, Any]] = []
    for sp in sorted(set(screenshot_paths)):
        if sp.is_file():
            try:
                img = wave9.decode_png_bytes(sp.read_bytes())
                my, sy = wave9.measure_image_luma(img)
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
                shot_audits.append(
                    {"file": sp.name, "path": str(sp), "error": str(exc), "non_blank": False}
                )

    return {
        "slot_id": slot.get("slot_id"),
        "platform": slot.get("platform"),
        "role": slot.get("role"),
        "form_factor": slot.get("form_factor"),
        "device_key": device_key,
        "build_id": build_id,
        "session_id": session_id,
        "dashboard_url": dashboard_url,
        "session_status": session_status,
        "testcases_passed": tc_pass,
        "testcases_total": len(tcs),
        "testcases": tc_rows,
        "receipts_count": len(receipts),
        "receipts": receipts,
        "traffic_stats_deltas": list(parsed_logs.get("traffic_stats_deltas") or []),
        "ambient_egress_bytes": parsed_logs.get("ambient_egress_bytes"),
        "zero_egress_verified": bool(parsed_logs.get("zero_egress_verified")),
        "violations": list(parsed_logs.get("violations") or []),
        "applied_conditions": dict(applied_conditions),
        "capability_fallbacks": list(capability_fallbacks),
        "screenshot_paths": [str(p) for p in sorted(set(screenshot_paths)) if p.is_file()],
        "screenshot_audits": shot_audits,
    }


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
    gps_location: str = rw.DEFAULT_GEOFENCE_COORDINATES["geofence_enter_home"],
    enable_biometric: bool = True,
    enable_apple_pay: bool = True,
    sim_carrier: str = "no-sim",
    low_battery_pct: int = 15,
    extra_pool_devices: Sequence[str] = (),
) -> Tuple[List[Dict[str, Any]], List[Dict[str, Any]]]:
    """Upload binaries and run Invisible Forces & Smart Coach live in batches <= 2."""
    plat = platform.strip().lower()
    if plat not in ("android", "ios"):
        raise ValueError(f"Unsupported platform: {platform}")
    api_base = ESPRESSO_API if plat == "android" else XCUITEST_API
    batches = plan_execution_batches(resolved_slots, plat, batch_size=batch_size)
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
        print(f"[launch] {plat} batch {b_idx}: {batch_devs}", flush=True)
        code, body, final_payload, fb_notes = _launch_build_with_condition_fallback(
            api_base=api_base,
            plat=plat,
            batch_devs=batch_devs,
            remaining_pool=remaining_pool,
            app_url=app_url,
            suite_url=suite_url,
            network_profile=network_profile,
            gps_location=gps_location,
            enable_biometric=enable_biometric,
            enable_apple_pay=enable_apple_pay,
            sim_carrier=sim_carrier,
            low_battery_pct=low_battery_pct,
            batch_index=b_idx,
            user=user,
            key=key,
        )
        resp = json.loads(body) if body.strip() else {}
        build_id = resp.get("build_id")

        applied_conditions = {
            "networkProfile": final_payload.get("networkProfile"),
            "gpsLocation": final_payload.get("gpsLocation"),
            "enableBiometric": bool(final_payload.get("enableBiometric")),
            "applePay": bool(final_payload.get("applePay")),
            "sim_carrier": sim_carrier,
            "low_battery_pct": low_battery_pct,
        }

        if code not in (200, 201) or not build_id:
            err_msg = sanitize_text(body, user, key)[:400]
            builds_meta.append(
                {
                    "batch": b_idx,
                    "platform": plat,
                    "build_id": None,
                    "status": "launch_failed",
                    "devices": batch_devs,
                    "applied_conditions": applied_conditions,
                    "capability_fallbacks": fb_notes,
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
                sanitize_text(json.dumps(detail, indent=2), user, key) + "\n",
                encoding="utf-8",
            )

            tcs = wave9._iter_session_testcases(detail)
            tc_pass = sum(
                1 for tc in tcs if str(tc.get("status", "")).lower() == "passed"
            )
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
            parsed = parse_invisible_forces_logs(log_bodies, platform=plat)

            # Enforce strict receipt + zero-egress honesty on session status
            if sess_status == "passed" and (
                not parsed["zero_egress_verified"] or parsed["violations"]
            ):
                sess_status = "failed"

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
                if wave9._download_asset(su, out_p, user, key):
                    pulled_shots.append(out_p)

            if isinstance(video_url, str) and video_url.startswith("http"):
                mp4_path = dev_dir / "session_video.mp4"
                if wave9._download_asset(video_url, mp4_path, user, key):
                    dur = wave9._probe_video_duration(mp4_path)
                    receipts = list(parsed.get("receipts") or [])
                    if any(r.get("milestones") for r in receipts):
                        pulled_shots.extend(
                            wave9.extract_aligned_milestone_frames(
                                mp4_path, tcs, receipts, shots_dir, dur
                            )
                        )
                    if not pulled_shots and dur > 0.5:
                        pulled_shots.extend(
                            _extract_evenly_spaced_video_frames(
                                mp4_path, tcs, shots_dir, dur, num_frames=4
                            )
                        )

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
                applied_conditions=applied_conditions,
                capability_fallbacks=fb_notes,
            )
            (dev_dir / "parsed_receipt.json").write_text(
                sanitize_text(
                    json.dumps({"record": rec, "parsed_logs": parsed}, indent=2),
                    user,
                    key,
                )
                + "\n",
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
    realworld_conditions: Optional[Mapping[str, Any]] = None,
) -> Dict[str, Any]:
    """Build honest summary payload separating live real-device proof from dry-run plans."""
    ts = dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    total = len(records)
    passing = sum(
        1 for r in records if str(r.get("session_status", "")).lower() == "passed"
    )
    zero_egress = sum(1 for r in records if r.get("zero_egress_verified"))
    total_shots = sum(len(r.get("screenshot_paths") or []) for r in records)

    if mode == "live":
        all_ok = total > 0 and passing == total and zero_egress == total
        trust_state = (
            "live_real_device_verified" if all_ok else "live_partial_or_failed"
        )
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
        "live_uploads_performed": 0 if mode != "live" else len({b.get("platform") for b in builds if b.get("platform")}) * 2,
        "devices_total": total,
        "devices_passing": passing,
        "devices_zero_egress_verified": zero_egress,
        "all_devices_zero_egress_verified": (total > 0 and zero_egress == total),
        "total_screenshots_pulled": total_shots,
        "realworld_conditions": dict(realworld_conditions or {}),
        "contact_sheet": dict(contact_sheet_meta) if contact_sheet_meta else None,
        "device_resolution": list(resolved_slots),
        "builds": list(builds),
        "devices": list(records),
    }


def render_report_markdown(summary: Mapping[str, Any]) -> str:
    """Render an honest Markdown verification report."""
    lines: List[str] = [
        "# BrowserStack Invisible Forces & Smart Coach Real-Device Verification Report",
        "",
        f"- **Schema:** `{summary.get('schema_version')}`",
        f"- **Mode / Trust State:** `{summary.get('mode')}` / `{summary.get('trust_state')}`",
        f"- **Timestamp (UTC):** `{summary.get('timestamp_utc')}`",
        f"- **Concurrency Cap:** `batch_size <= {summary.get('concurrency_limit')}`",
        f"- **Devices Passing:** `{summary.get('devices_passing')}/{summary.get('devices_total')}`",
        f"- **Strict 0 B Ambient Egress:** `{summary.get('devices_zero_egress_verified')}/{summary.get('devices_total')}`",
        f"- **Physical Device Screenshots Pulled:** `{summary.get('total_screenshots_pulled')}`",
        "",
        "## Real-Device Matrix Results",
        "",
        "| Platform | Device | Status | Testcases | 0 B Egress | Receipts | Conditions Applied | Shots | Build / Session |",
        "|---|---|---|---|---|---|---|---|---|",
    ]
    for rec in summary.get("devices") or []:
        plat = str(rec.get("platform") or "").upper()
        dev = str(rec.get("device_key") or "unknown")
        st = str(rec.get("session_status") or "unknown").upper()
        tcs = f"{rec.get('testcases_passed', 0)}/{rec.get('testcases_total', 0)}"
        eg = (
            "0 B PASS"
            if rec.get("zero_egress_verified")
            else f"{rec.get('ambient_egress_bytes')} B"
        )
        rec_n = int(rec.get("receipts_count") or 0)
        cond = rec.get("applied_conditions") or {}
        cond_str = (
            f"net={cond.get('networkProfile')}, bio={cond.get('enableBiometric')}, "
            f"pay={cond.get('applePay')}, bat={cond.get('low_battery_pct')}%"
        )
        shots_n = len(rec.get("screenshot_paths") or [])
        bid = str(rec.get("build_id") or "-")[:10]
        sid = str(rec.get("session_id") or "-")[:10]
        lines.append(
            f"| {plat} | {dev} | {st} | {tcs} | {eg} | {rec_n} | `{cond_str}` | {shots_n} | `{bid}` / `{sid}` |"
        )

    lines.extend(["", "## BrowserStack Builds", ""])
    for b in summary.get("builds") or []:
        lines.append(
            f"- **Batch {b.get('batch')} ({str(b.get('platform') or '').upper()})**: "
            f"build_id=`{b.get('build_id')}`, status=`{b.get('status')}`, devices=`{b.get('devices')}`, "
            f"fallbacks=`{b.get('capability_fallbacks')}`, url={b.get('dashboard_url') or 'n/a'}"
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

    return "\n".join(lines) + "\n"


def merge_platform_results(
    existing_blob: Optional[Mapping[str, Any]],
    new_resolved: Sequence[Mapping[str, Any]],
    new_builds: Sequence[Mapping[str, Any]],
    new_records: Sequence[Mapping[str, Any]],
    *,
    preserve_passing: bool = False,
) -> Tuple[List[Dict[str, Any]], List[Dict[str, Any]], List[Dict[str, Any]]]:
    """Merge newly executed platform results into existing results while optionally preserving passing slots."""
    if not preserve_passing or not isinstance(existing_blob, Mapping):
        return list(new_resolved), list(new_builds), list(new_records)

    existing_records = [dict(r) for r in (existing_blob.get("records") or []) if isinstance(r, Mapping)]
    existing_resolved = [dict(s) for s in (existing_blob.get("resolved_slots") or []) if isinstance(s, Mapping)]
    existing_builds = [dict(b) for b in (existing_blob.get("builds") or []) if isinstance(b, Mapping)]

    passing_by_slot: Dict[str, Dict[str, Any]] = {}
    for rec in existing_records:
        sid = str(rec.get("slot_id") or "")
        if sid and str(rec.get("session_status", "")).lower() == "passed" and rec.get("zero_egress_verified"):
            passing_by_slot[sid] = rec

    new_by_slot = {str(r.get("slot_id") or ""): dict(r) for r in new_records if r.get("slot_id")}
    merged_records: List[Dict[str, Any]] = []
    seen_slots: Set[str] = set()
    for rec in existing_records:
        sid = str(rec.get("slot_id") or "")
        if sid in passing_by_slot:
            merged_records.append(passing_by_slot[sid])
        elif sid in new_by_slot:
            merged_records.append(new_by_slot[sid])
        else:
            merged_records.append(rec)
        if sid:
            seen_slots.add(sid)
    for rec in new_records:
        sid = str(rec.get("slot_id") or "")
        if not sid or sid not in seen_slots:
            merged_records.append(dict(rec))
            if sid:
                seen_slots.add(sid)

    res_by_slot = {str(s.get("slot_id") or ""): dict(s) for s in existing_resolved if s.get("slot_id")}
    for s in new_resolved:
        sid = str(s.get("slot_id") or "")
        if sid and sid not in passing_by_slot:
            res_by_slot[sid] = dict(s)
        elif sid and sid not in res_by_slot:
            res_by_slot[sid] = dict(s)

    merged_builds = existing_builds + [dict(b) for b in new_builds]
    return list(res_by_slot.values()), merged_builds, merged_records


def parse_args(argv: Optional[Sequence[str]] = None) -> argparse.Namespace:
    p = argparse.ArgumentParser(
        description=(
            "BrowserStack Live Real-Device Verification for Invisible Forces & Smart Coach "
            "(100% Python 3.9+ stdlib-only)."
        )
    )
    p.add_argument(
        "--dry-run",
        action="store_true",
        help="Emit honest plan, summary.json, report.md & contact sheet without BrowserStack calls.",
    )
    p.add_argument("--execute-ios", action="store_true", help="Run live iOS XCUITest v2.")
    p.add_argument("--execute-android", action="store_true", help="Run live Android Espresso v2.")
    p.add_argument("--execute-all", action="store_true", help="Run both live Android and iOS.")
    p.add_argument(
        "--batch-size",
        type=int,
        default=MAX_CONCURRENT_SESSIONS,
        help="Max concurrent BrowserStack sessions (clamped to <= 2).",
    )
    p.add_argument("--network-profile", type=str, default="airplane-mode")
    p.add_argument(
        "--gps-location",
        type=str,
        default=rw.DEFAULT_GEOFENCE_COORDINATES["geofence_enter_home"],
    )
    p.add_argument("--disable-biometric", action="store_true")
    p.add_argument("--disable-apple-pay", action="store_true")
    p.add_argument("--sim-carrier", type=str, default="no-sim")
    p.add_argument("--low-battery-pct", type=int, default=15)
    p.add_argument("--android-apk", type=pathlib.Path, default=DEFAULT_ANDROID_APK)
    p.add_argument("--android-test-apk", type=pathlib.Path, default=DEFAULT_ANDROID_TEST_APK)
    p.add_argument("--ios-ipa", type=pathlib.Path, default=DEFAULT_IOS_IPA)
    p.add_argument("--ios-runner-zip", type=pathlib.Path, default=DEFAULT_IOS_RUNNER_ZIP)
    p.add_argument("--catalog-file", type=pathlib.Path, default=None)
    p.add_argument("--output-dir", type=pathlib.Path, default=DEFAULT_OUTPUT_DIR)
    p.add_argument("--mcp-config", type=pathlib.Path, default=None)
    p.add_argument(
        "--preserve-passing",
        action="store_true",
        help="Preserve already-passing device records in existing android_results.json / ios_results.json.",
    )
    p.add_argument(
        "--slots",
        type=str,
        default="",
        help="Optional comma-separated slot_ids to execute (e.g. ios_iphone_flagship).",
    )
    return p.parse_args(argv)


def main(argv: Optional[Sequence[str]] = None) -> int:
    args = parse_args(argv)
    run_ios = bool(args.execute_ios or args.execute_all)
    run_android = bool(args.execute_android or args.execute_all)
    live = run_ios or run_android
    batch_size = clamp_batch_size(args.batch_size)
    args.output_dir.mkdir(parents=True, exist_ok=True)

    enable_bio = not args.disable_biometric
    enable_apple_pay = not args.disable_apple_pay
    rw_conditions_meta = {
        "network_profile_requested": args.network_profile,
        "ios_network_profile_normalized": rw.normalize_network_profile_for_platform(
            args.network_profile, "ios"
        ),
        "gps_location": rw.validate_gps_location(args.gps_location),
        "enable_biometric": enable_bio,
        "enable_apple_pay_ios": enable_apple_pay,
        "sim_carrier": args.sim_carrier,
        "low_battery_pct": max(1, min(100, int(args.low_battery_pct))),
    }

    if not live:
        offline_catalog: Optional[List[wave9.CatalogDevice]] = None
        catalog_source = "offline_plan"
        if args.catalog_file is not None:
            raw_cat = json.loads(args.catalog_file.read_text(encoding="utf-8"))
            offline_catalog = wave9.parse_devices_catalog(raw_cat)
            catalog_source = str(args.catalog_file)

        resolved = resolve_device_slots(
            TARGET_DEVICE_SLOTS,
            offline_catalog,
            allow_unverified=(offline_catalog is None),
        )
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
                applied_conditions={
                    "networkProfile": rw.normalize_network_profile_for_platform(
                        args.network_profile, str(sl.get("platform") or "android")
                    ),
                    "gpsLocation": rw_conditions_meta["gps_location"],
                    "enableBiometric": enable_bio,
                    "applePay": enable_apple_pay and sl.get("platform") == "ios",
                    "sim_carrier": args.sim_carrier,
                    "low_battery_pct": rw_conditions_meta["low_battery_pct"],
                },
            )
            for sl in resolved
        ]
        sheet_meta = render_invisible_forces_contact_sheet(
            records,
            args.output_dir / "invisible_forces_real_device_contact_sheet.png",
            mode="dry-run",
        )
        summary = build_summary(
            mode="dry-run",
            resolved_slots=resolved,
            builds=[],
            records=records,
            catalog_source=catalog_source,
            contact_sheet_meta=sheet_meta,
            realworld_conditions=rw_conditions_meta,
        )
        (args.output_dir / "summary.json").write_text(
            json.dumps(summary, indent=2) + "\n", encoding="utf-8"
        )
        (args.output_dir / "report.md").write_text(
            render_report_markdown(summary), encoding="utf-8"
        )
        print(
            f"[dry-run] trust_state={summary['trust_state']} batch_size={batch_size} "
            f"-> {args.output_dir / 'summary.json'}",
            flush=True,
        )
        return 0

    cfg_paths = (args.mcp_config,) if args.mcp_config else DEFAULT_MCP_CONFIG_PATHS
    user, key = load_browserstack_credentials(cfg_paths, allow_mcp_fallback=True)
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
            if d.platform == "android"
            and d.os_major >= 13
            and not d.is_beta
            and d.device_key not in claimed_and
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
            gps_location=args.gps_location,
            enable_biometric=enable_bio,
            enable_apple_pay=False,
            sim_carrier=args.sim_carrier,
            low_battery_pct=args.low_battery_pct,
            extra_pool_devices=extra_and,
        )
        and_fp = args.output_dir / "android_results.json"
        existing_and = json.loads(and_fp.read_text(encoding="utf-8")) if (args.preserve_passing and and_fp.is_file()) else None
        m_and_res, m_and_builds, m_and_recs = merge_platform_results(
            existing_and,
            [s for s in resolved if s.get("platform") == "android"],
            b_and,
            r_and,
            preserve_passing=args.preserve_passing,
        )
        and_fp.write_text(
            sanitize_text(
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
            if d.platform == "ios"
            and d.os_major >= 16
            and not d.is_beta
            and d.device_key not in claimed_ios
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
            gps_location=args.gps_location,
            enable_biometric=enable_bio,
            enable_apple_pay=enable_apple_pay,
            sim_carrier=args.sim_carrier,
            low_battery_pct=args.low_battery_pct,
            extra_pool_devices=extra_ios,
        )
        ios_fp = args.output_dir / "ios_results.json"
        existing_ios = json.loads(ios_fp.read_text(encoding="utf-8")) if (args.preserve_passing and ios_fp.is_file()) else None
        m_ios_res, m_ios_builds, m_ios_recs = merge_platform_results(
            existing_ios,
            [s for s in resolved if s.get("platform") == "ios"],
            b_ios,
            r_ios,
            preserve_passing=args.preserve_passing,
        )
        ios_fp.write_text(
            sanitize_text(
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
    records: List[Dict[str, Any]] = []
    for fname in ("android_results.json", "ios_results.json"):
        fp = args.output_dir / fname
        if fp.is_file():
            blob = json.loads(fp.read_text(encoding="utf-8"))
            merged_resolved.extend(blob.get("resolved_slots") or [])
            builds.extend(blob.get("builds") or [])
            records.extend(blob.get("records") or [])
    if not merged_resolved:
        merged_resolved = list(resolved)

    sheet_meta = render_invisible_forces_contact_sheet(
        records,
        args.output_dir / "invisible_forces_real_device_contact_sheet.png",
        mode="live",
    )
    summary = build_summary(
        mode="live",
        resolved_slots=merged_resolved,
        builds=builds,
        records=records,
        catalog_source=catalog_source,
        contact_sheet_meta=sheet_meta,
        realworld_conditions=rw_conditions_meta,
    )
    (args.output_dir / "summary.json").write_text(
        sanitize_text(json.dumps(summary, indent=2), user, key) + "\n",
        encoding="utf-8",
    )
    (args.output_dir / "report.md").write_text(
        sanitize_text(render_report_markdown(summary), user, key),
        encoding="utf-8",
    )
    print(
        f"[complete] trust_state={summary['trust_state']} "
        f"{summary['devices_passing']}/{summary['devices_total']} PASS | "
        f"0 B egress {summary['devices_zero_egress_verified']}/{summary['devices_total']} | "
        f"shots={summary['total_screenshots_pulled']}",
        flush=True,
    )
    return 0 if summary["trust_state"] == "live_real_device_verified" else 1


if __name__ == "__main__":
    raise SystemExit(main())
