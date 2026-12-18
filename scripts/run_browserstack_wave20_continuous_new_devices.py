#!/usr/bin/env python3
"""BrowserStack Wave 20 Continuous New-Device Runner & Visual Evaluation Harness.

Continuously discovers untested physical Android phones/tablets and iPhones/iPads from the
live BrowserStack App Automate catalog via `browserstack_brand_coverage_planner`, executes
the extended 8-milestone v0.9.20 visual & functional suites (`Wave20ContinuousNewDeviceInstrumentedTest`
on Android, `Wave20ContinuousNewDeviceRealDeviceUITests` on iOS/iPadOS) in `<= 2`-device
quiescence-gated batches (`MAX_CONCURRENT_SESSIONS = 2`, iPads isolated from iPhones), and
evaluates every pulled screenshot + dense video frame through `audit_browserstack_visual_integrity`.

100% Python 3.9+ standard-library only (`--without-pip` bare-venv safe, zero f-string backslashes).
In-memory BrowserStack credentials only; zero secret persistence.
"""
from __future__ import annotations

import argparse
import datetime as dt
import hashlib
import json
import pathlib
import re
import sys
import time
from typing import Any, Dict, List, Mapping, Optional, Sequence, Tuple

SCRIPT_DIR = pathlib.Path(__file__).resolve().parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

import audit_browserstack_visual_integrity as vis_audit  # noqa: E402
import browserstack_brand_coverage_planner as planner  # noqa: E402
import run_browserstack_realworld_conditions as rw  # noqa: E402
import run_browserstack_substrate_deep_visual_tour as tour  # noqa: E402
import run_browserstack_wave9_visual_craft as wave9  # noqa: E402
import run_browserstack_wave12_frontier_shield_and_care as wave12  # noqa: E402
import run_browserstack_wave18_hardened_control_plane as wave18  # noqa: E402

SCHEMA_VERSION = "selfware-bs-wave20-continuous-new-devices/1.0"
SUITE_NAME = "browserstack_wave20_continuous_new_devices"
RECEIPT_MARKER = "SELFWARE_WAVE20_RECEIPT:"
RECEIPT_PART_MARKER = "SELFWARE_WAVE20_RECEIPT_PART:"
MASTER_BOARD_FILENAME = "wave20_continuous_master_board.png"
VISUAL_AUDIT_FILENAME = "visual_integrity_audit.json"
FRAME_MANIFEST_FILENAME = "frame_by_frame_manifest.json"
MAX_CONCURRENT_SESSIONS = 2

DEFAULT_PKG_DIR = pathlib.Path("/tmp/sw-wave20-pkg")
DEFAULT_ANDROID_APK = DEFAULT_PKG_DIR / "app-debug.apk"
DEFAULT_ANDROID_TEST_APK = DEFAULT_PKG_DIR / "app-debug-androidTest.apk"
DEFAULT_IOS_IPA = DEFAULT_PKG_DIR / "SelfwareSubstrate-ios-arm64.ipa"
DEFAULT_IOS_RUNNER_ZIP = DEFAULT_PKG_DIR / "SelfwareSubstrateRealDeviceUITests-Runner.zip"
DEFAULT_XCFRAMEWORK = DEFAULT_PKG_DIR / "SelfwareCore.xcframework"
DEFAULT_OUTPUT_DIR = pathlib.Path(
    "/Users/ivo/.gemini/antigravity-cli/brain/90e50ec0-cd2a-463e-95e5-3560cbc1c639/"
    "browserstack_wave20_continuous_new_devices"
)

ANDROID_TEST_CLASSES: Tuple[str, ...] = (
    "design.selfware.substrate.Wave20ContinuousNewDeviceInstrumentedTest",
)
IOS_ONLY_TESTING: Tuple[str, ...] = (
    "SelfwareSubstrateRealDeviceUITests/Wave20ContinuousNewDeviceRealDeviceUITests",
)

EXPECTED_WAVE20_MILESTONES: Tuple[str, ...] = (
    "01_v0920_shell_search_filter_and_kaleido_day",
    "02_v0920_nocturne_night_global_persistence",
    "03_v0920_blocked_approve_cta_desaturated_and_no_bleed",
    "04_v0920_models_sideload_gguf_and_lan_rebind_guard",
    "05_v0920_composable_app_forge_single_line_buttons_and_edges",
    "06_v0920_pq_wallet_offline_shamir_qr_modal",
    "07_v0920_phi_meta_studiodepth_and_flowy_gallery",
    "08_v0920_airgap_quiescence_zero_egress_and_honest_posture",
)

DAY_MILESTONES: Tuple[str, ...] = ("01_v0920_shell_search_filter_and_kaleido_day",)
NIGHT_MILESTONES: Tuple[str, ...] = (
    "02_v0920_nocturne_night_global_persistence",
    "03_v0920_blocked_approve_cta_desaturated_and_no_bleed",
    "04_v0920_models_sideload_gguf_and_lan_rebind_guard",
    "06_v0920_pq_wallet_offline_shamir_qr_modal",
    "08_v0920_airgap_quiescence_zero_egress_and_honest_posture",
)

REQUIRED_COMMON_ASSERTIONS: Tuple[str, ...] = (
    "unified_search_and_kaleido_day_verified",
    "nocturne_night_polarity_and_persistence_verified",
    "blocked_approve_cta_disabled_zero_green_pixels",
    "airgapped_gguf_sideload_enabled_verified",
    "composable_single_line_buttons_and_swapp_vault_verified",
    "pq_offline_iso_qr_and_http_rejection_verified",
    "phi_meta_no_studiodepth_and_flowy_gallery_verified",
)

DEFAULT_PRIORITY_NEW_DEVICES: Tuple[Tuple[str, str], ...] = (
    ("android", "Google Pixel 9 Pro-15.0"),
    ("android", "Google Pixel 11-17.0"),
    ("android", "Google Pixel 11 Pro-17.0"),
    ("android", "Google Pixel 10 Pro XL-16.0"),
    ("android", "Samsung Galaxy S24-16.0"),
    ("android", "Samsung Galaxy S25-15.0"),
    ("android", "Samsung Galaxy S23 Ultra-13.0"),
    ("android", "Samsung Galaxy S22 Ultra-12.0"),
    ("ios", "iPad Air 13 2025-18"),
    ("ios", "iPad Pro 11 2025-26"),
    ("ios", "iPad Air 11 2026-26"),
    ("ios", "iPad 10th-27"),
)


def clamp_batch_size(batch_size: int) -> int:
    """Enforce BrowserStack App Automate concurrency limit (`1 <= batch_size <= 2`)."""
    return max(1, min(MAX_CONCURRENT_SESSIONS, int(batch_size)))


def infer_platform_and_form_factor(device_key: str) -> Tuple[str, str]:
    """Infer (`android` | `ios`, `phone` | `tablet`) from a BrowserStack `Device-OS` key."""
    low = device_key.strip().lower()
    if low.startswith("iphone") or low.startswith("ipad"):
        plat = "ios"
    else:
        plat = "android"
    if "ipad" in low or "tab " in low or "tablet" in low:
        form = "tablet"
    else:
        form = "phone"
    return plat, form


def build_slots_from_device_keys(
    device_keys: Sequence[str],
    *,
    catalog: Optional[Sequence[wave9.CatalogDevice]] = None,
    allow_unverified: bool = False,
) -> List[Dict[str, Any]]:
    """Convert explicit or planner-discovered BrowserStack `Device-OS` keys into resolved slots."""
    cat_index: Dict[str, wave9.CatalogDevice] = {}
    if catalog is not None:
        for d in catalog:
            cat_index[wave9.normalize_device_key(d.device_key)] = d

    resolved: List[Dict[str, Any]] = []
    seen: set[str] = set()
    for raw_key in device_keys:
        clean = raw_key.strip()
        if not clean:
            continue
        norm = wave9.normalize_device_key(clean)
        if norm in seen:
            continue
        matched = cat_index.get(norm)
        if matched is None and catalog is not None and not allow_unverified:
            continue
        actual_key = matched.device_key if matched is not None else clean
        plat, form = infer_platform_and_form_factor(actual_key)
        slug = wave9.slugify(actual_key)
        seen.add(norm)
        resolved.append(
            {
                "slot_id": f"{plat}_{slug}",
                "platform": plat,
                "form_factor": form,
                "device_group": f"wave20_continuous_{plat}_{form}",
                "role": f"Wave 20 Continuous New-Device Visual & Functional Audit ({actual_key})",
                "preferred": actual_key,
                "resolved_device": actual_key,
                "catalog_verified": matched is not None,
            }
        )
    return resolved


def discover_untested_priority_device_keys(
    *,
    raw_catalog: Sequence[Mapping[str, Any]],
    summaries_roots: Sequence[pathlib.Path],
    wave_size: int = 12,
    already_verified_keys: Sequence[str] = (),
    min_android_os: int = 12,
    min_ios_os: int = 17,
) -> Tuple[List[str], Dict[str, Any]]:
    """Run `browserstack_brand_coverage_planner` against live/cached catalog to select new devices."""
    catalog_devs = planner.parse_catalog(
        list(raw_catalog),
        exclude_zero_limit=True,
    )
    tested_by_key: Dict[str, Any] = {}
    loaded_files: List[str] = []
    for root_dir in summaries_roots:
        recs, files = planner.discover_tested_devices(root_dir)
        loaded_files.extend(files)
        for rec in recs:
            k = wave9.normalize_device_key(rec.device_key)
            prev = tested_by_key.get(k)
            if prev is None or (rec.is_passing and not prev.is_passing):
                tested_by_key[k] = rec
    tested_records = list(tested_by_key.values())
    already_norm = {wave9.normalize_device_key(k) for k in already_verified_keys if k.strip()}

    plan = planner.build_coverage_plan(
        catalog_devs,
        tested_records,
        summaries_loaded=loaded_files,
        wave_size=max(wave_size + len(already_norm), 8),
        batch_size=MAX_CONCURRENT_SESSIONS,
        min_android_os=min_android_os,
        min_ios_os=min_ios_os,
        include_beta=False,
        regression_rechecks=(),
        catalog_source="live_browserstack_catalog",
    )
    keys: List[str] = []
    for item in plan.get("next_priority_wave") or []:
        if not isinstance(item, Mapping):
            continue
        dk = str(item.get("device_key") or "").strip()
        if not dk:
            continue
        if wave9.normalize_device_key(dk) in already_norm:
            continue
        keys.append(dk)
        if len(keys) >= wave_size:
            break
    return keys, plan


def plan_wave20_batches(
    resolved_slots: Sequence[Mapping[str, Any]],
    platform: str,
    batch_size: int = MAX_CONCURRENT_SESSIONS,
) -> List[List[Mapping[str, Any]]]:
    """Group resolved slots into `<= 2` device batches, isolating iPads from iPhones."""
    return wave18.plan_wave18_batches(resolved_slots, platform, batch_size=clamp_batch_size(batch_size))


def build_wave20_payload(
    *,
    platform: str,
    devices: Sequence[str],
    app_url: str,
    test_suite_url: str,
    network_profile: Optional[str] = "airplane-mode",
    batch_index: int = 1,
) -> Dict[str, Any]:
    """Construct BrowserStack Espresso v2 or XCUITest v2 payload for Wave 20."""
    plat = platform.strip().lower()
    if plat not in ("android", "ios"):
        raise ValueError(f"Unsupported platform: {platform}")
    capped = list(devices)[:MAX_CONCURRENT_SESSIONS]
    if not capped:
        raise ValueError(f"At least one {plat} device is required.")

    needs_unprofiled_ios = plat == "ios" and any(
        wave18._ios_device_needs_runner_trust_unprofiled(d) for d in capped
    )
    resolved_net = (
        None
        if (network_profile is None or needs_unprofiled_ios)
        else rw.normalize_network_profile_for_platform(network_profile, plat)
    )

    env_params: Dict[str, str] = {
        "SELFWARE_QA_PROFILE": "wave20_continuous_new_devices",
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
        "project": f"Selfware-v0.9.20-Wave20ContinuousNewDevices-{plat.upper()}",
        "buildTag": f"wave20-continuous-new-devices-{plat}-b{batch_index}",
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


def _reassemble_wave20_chunked_receipts(combined: str) -> List[Dict[str, Any]]:
    """Reassemble `SELFWARE_WAVE20_RECEIPT_PART:i/N:...` lines when Android logcat truncates long lines."""
    part_re = re.compile(r"SELFWARE_WAVE20_RECEIPT_PART:(\d+)/(\d+):(.*)$")
    buckets: Dict[int, Dict[int, str]] = {}
    results: List[Dict[str, Any]] = []
    for raw_line in combined.splitlines():
        m = part_re.search(raw_line.strip())
        if not m:
            continue
        idx = int(m.group(1))
        tot = int(m.group(2))
        chunk = m.group(3)
        slot = buckets.setdefault(tot, {})
        slot[idx] = chunk
        if len(slot) == tot and all(k in slot for k in range(1, tot + 1)):
            joined = "".join(slot[k] for k in range(1, tot + 1)).strip()
            buckets.pop(tot, None)
            try:
                obj = json.loads(joined)
                if isinstance(obj, dict):
                    results.append(obj)
            except ValueError:
                pass
    return results


def parse_wave20_logs(log_texts: Sequence[str]) -> Dict[str, Any]:
    """Parse `SELFWARE_WAVE20_RECEIPT:` JSON payloads and milestone log lines."""
    combined = "\n".join(log_texts)
    receipts: List[Dict[str, Any]] = []
    seen_cases: set[str] = set()

    instr_marker = RECEIPT_MARKER[:-1] + "=" if RECEIPT_MARKER.endswith(":") else RECEIPT_MARKER + "="
    for line in combined.splitlines():
        matched_marker = (
            RECEIPT_MARKER
            if RECEIPT_MARKER in line
            else (instr_marker if instr_marker in line else None)
        )
        if matched_marker is None:
            continue
        raw_json = line.split(matched_marker, 1)[1].strip()
        end_brace = raw_json.rfind("}")
        if end_brace > 0:
            raw_json = raw_json[: end_brace + 1]
        try:
            obj = json.loads(raw_json)
            if isinstance(obj, dict):
                tc_key = str(obj.get("testcase_name") or len(receipts))
                if tc_key not in seen_cases:
                    seen_cases.add(tc_key)
                    receipts.append(obj)
        except ValueError:
            continue

    for chunk_obj in _reassemble_wave20_chunked_receipts(combined):
        tc_key = str(chunk_obj.get("testcase_name") or len(receipts))
        if tc_key not in seen_cases:
            seen_cases.add(tc_key)
            receipts.append(chunk_obj)

    if not receipts:
        return {
            "receipt_found": False,
            "receipts": [],
            "zero_egress_verified": False,
            "all_wave20_assertions_verified": False,
            "missing_assertions": list(REQUIRED_COMMON_ASSERTIONS),
            "cta_bright_green_pixels": None,
            "day_night_luma_delta": None,
            "violations": ["wave20_receipt_missing"],
        }

    rec = receipts[0]
    assertions = rec.get("assertions") if isinstance(rec.get("assertions"), Mapping) else {}
    missing = [k for k in REQUIRED_COMMON_ASSERTIONS if assertions.get(k) is not True]
    zero_eg = bool(
        rec.get("zero_egress_verified") is True
        and int(rec.get("cloud_egress_bytes") or 0) == 0
        and int(rec.get("ambient_egress_bytes") or 0) == 0
    )
    green_px = assertions.get("cta_bright_green_pixels")
    if green_px is not None and int(green_px) != 0:
        missing.append(f"cta_bright_green_pixels_nonzero:{green_px}")
    violations = list(rec.get("violations") or []) + [f"missing_assertion:{m}" for m in missing]
    return {
        "receipt_found": True,
        "receipts": receipts,
        "zero_egress_verified": zero_eg,
        "all_wave20_assertions_verified": len(missing) == 0 and len(rec.get("violations") or []) == 0,
        "missing_assertions": missing,
        "cta_bright_green_pixels": int(green_px) if isinstance(green_px, (int, float)) else 0,
        "day_night_luma_delta": assertions.get("day_night_luma_delta"),
        "bottom_strip_std_luma": assertions.get("bottom_strip_std_luma"),
        "composable_max_header_btn_height": (
            assertions.get("composable_max_header_btn_height_dp")
            if assertions.get("composable_max_header_btn_height_dp") is not None
            else assertions.get("composable_max_header_btn_height_pt")
        ),
        "endpoint_tier_label": assertions.get("endpoint_tier_label") or rec.get("endpoint_pill_label"),
        "violations": violations,
    }


def evaluate_wave20_screenshots_visual_integrity(
    screenshot_paths: Sequence[pathlib.Path],
) -> Dict[str, Any]:
    """Run `audit_browserstack_visual_integrity.audit_png_file` across a device's milestone PNGs."""
    audits: List[Dict[str, Any]] = []
    defect_codes: List[str] = []
    healthy_count = 0
    day_luma: Optional[float] = None
    night_lumas: List[float] = []

    for png in sorted(screenshot_paths):
        if not png.is_file():
            continue
        stem = png.stem
        expected_theme: Optional[str] = None
        if stem in DAY_MILESTONES:
            expected_theme = "light"
        elif stem in NIGHT_MILESTONES:
            expected_theme = "dark"
        caption_hint = "Kaleido Archival Day" if expected_theme == "light" else (
            "Nocturne Intaglio Night" if expected_theme == "dark" else stem
        )
        res = vis_audit.audit_png_file(png, caption=caption_hint)
        codes = list(res.get("gate_failures") or [])
        if res.get("bottom_bleed_through_suspect") is True and "BOTTOM_BLEED_THROUGH_SUSPECT" not in codes:
            codes.append("BOTTOM_BLEED_THROUGH_SUSPECT")
        mean_y = float(res.get("mean_luminance", res.get("raw_mean_luminance", 0.0)))
        std_y = float(res.get("std_luminance", res.get("raw_std_luminance", 0.0)))
        if stem in DAY_MILESTONES:
            day_luma = mean_y
        elif stem in NIGHT_MILESTONES:
            night_lumas.append(mean_y)
        is_healthy = bool(res.get("non_blank_healthy", True)) and len(codes) == 0
        if is_healthy:
            healthy_count += 1
        else:
            for c in codes or ["VISUAL_GATE_FAILED"]:
                defect_codes.append(f"{png.name}:{c}")
        audits.append(
            {
                "filename": png.name,
                "expected_theme": expected_theme,
                "active_luma_mean": round(mean_y, 4),
                "active_luma_std": round(std_y, 4),
                "bottom_bleed_through_suspect": bool(res.get("bottom_bleed_through_suspect", False)),
                "defect_codes": codes,
                "healthy": is_healthy,
            }
        )

    measured_delta: Optional[float] = None
    if day_luma is not None and night_lumas:
        measured_delta = round(day_luma - (sum(night_lumas) / len(night_lumas)), 4)
        if measured_delta < 0.16:
            defect_codes.append(f"INSUFFICIENT_DAY_NIGHT_DELTA:{measured_delta}")

    return {
        "audited_frames_count": len(audits),
        "healthy_frames_count": healthy_count,
        "all_frames_visually_healthy": len(audits) > 0 and len(defect_codes) == 0,
        "measured_png_day_night_luma_delta": measured_delta,
        "defect_codes": defect_codes,
        "frames": audits,
    }


def execute_wave20_platform(
    *,
    platform: str,
    app_artifact: pathlib.Path,
    test_artifact: pathlib.Path,
    resolved_slots: Sequence[Mapping[str, Any]],
    output_dir: pathlib.Path,
    user: str,
    key: str,
    batch_size: int = MAX_CONCURRENT_SESSIONS,
    omit_network_profile: bool = False,
    sample_fps: float = 1.0,
    max_frames: int = 60,
    preuploaded_app_url: str = "",
    preuploaded_suite_url: str = "",
) -> Tuple[str, str, List[Dict[str, Any]], List[Dict[str, Any]], List[Dict[str, Any]]]:
    """Upload (or reuse) app/test artifacts and execute Wave 20 batches on BrowserStack."""
    plat = platform.strip().lower()
    api_base = tour.ESPRESSO_API if plat == "android" else tour.XCUITEST_API
    batches = plan_wave20_batches(resolved_slots, plat, batch_size=batch_size)
    if not batches:
        return preuploaded_app_url, preuploaded_suite_url, [], [], []

    app_url = preuploaded_app_url.strip()
    suite_url = preuploaded_suite_url.strip()
    if not app_url:
        if not app_artifact.is_file():
            raise FileNotFoundError(f"Required {plat} app artifact missing: {app_artifact}")
        app_mib = app_artifact.stat().st_size / 1048576.0
        print(f"[upload] {app_artifact.name} ({app_mib:.1f} MiB) -> {plat} app", flush=True)
        app_url = wave9._upload_bs_file(api_base, "app", app_artifact, "app_url", user, key)
    if not suite_url:
        if not test_artifact.is_file():
            raise FileNotFoundError(f"Required {plat} test-suite artifact missing: {test_artifact}")
        suite_mib = test_artifact.stat().st_size / 1048576.0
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
        queue_snap = wave18.check_browserstack_queue_quiescent(user, key, wait_timeout_sec=180.0)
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
                    and any(wave18._ios_device_needs_runner_trust_unprofiled(d) for d in devs)
                )
            )
            else "airplane-mode"
        )
        fallbacks: List[str] = []
        build_id: Optional[str] = None
        used_payload: Dict[str, Any] = {}

        for _ in range(4):
            payload = build_wave20_payload(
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
            raise RuntimeError(f"Failed to start BrowserStack {plat} Wave 20 build for {devs}")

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
        print(f"[done]   {plat} batch {b_idx} build_id={build_id} status={b_status}", flush=True)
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
                (dev_dir / "session_detail.json").write_text(
                    wave12.sanitize_text(json.dumps(detail, indent=2), user, key) + newline,
                    encoding="utf-8",
                )

            tcs = wave9._iter_session_testcases(detail)
            tc_pass = sum(1 for tc in tcs if str(tc.get("status", "")).lower() == "passed")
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
            parsed = parse_wave20_logs(log_texts)
            recs_m = list(parsed.get("receipts") or [])
            first_milestones = (
                [m for m in (recs_m[0].get("milestones") or []) if isinstance(m, Mapping)]
                if recs_m
                else []
            )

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

            if plat == "ios" and direct_urls and first_milestones:
                pulled_shots.extend(
                    wave18._try_promote_ios_direct_attachments(
                        direct_urls, first_milestones, shots_dir, user, key
                    )
                )

            mp4_path: Optional[pathlib.Path] = None
            min_expected_dur = max(
                (float(m.get("elapsed_sec") or 0.0) for m in first_milestones),
                default=0.0,
            ) * 0.55
            if isinstance(video_url, str) and video_url.startswith("http"):
                clean_video_url = video_url.split("#")[0]
                cand_mp4 = dev_dir / "session_video.mp4"
                for attempt in range(7):
                    if (
                        wave9._download_asset(clean_video_url, cand_mp4, user, key)
                        and cand_mp4.stat().st_size >= 4096
                    ):
                        mp4_path = cand_mp4
                        probed = wave9._probe_video_duration(cand_mp4)
                        if min_expected_dur <= 10.0 or probed >= min_expected_dur or attempt == 6:
                            break
                    time.sleep(3.5)
                if mp4_path is not None:
                    dur = wave9._probe_video_duration(mp4_path)
                    if len(pulled_shots) < len(EXPECTED_WAVE20_MILESTONES) and any(
                        r.get("milestones") for r in recs_m
                    ):
                        pulled_shots = wave18.extract_wave18_named_frames(
                            mp4_path,
                            tcs,
                            recs_m,
                            shots_dir,
                            dur,
                            crop_pillarbox=(plat == "android"),
                        )
                    v_manifest = wave18.inspect_video_frame_by_frame(
                        mp4_path,
                        sample_fps=sample_fps,
                        max_frames=max_frames,
                        frames_dir=dev_dir / "video_frames",
                        crop_pillarbox=(plat == "android"),
                    )
                    v_manifest["slot_id"] = slot.get("slot_id")
                    v_manifest["device_key"] = dkey
                    (dev_dir / FRAME_MANIFEST_FILENAME).write_text(
                        wave12.sanitize_text(json.dumps(v_manifest, indent=2), user, key) + newline,
                        encoding="utf-8",
                    )
                    video_manifests.append(v_manifest)

            vis_result = evaluate_wave20_screenshots_visual_integrity(pulled_shots)
            all_ok = bool(
                sess_status == "passed"
                and parsed["zero_egress_verified"]
                and parsed["all_wave20_assertions_verified"]
                and vis_result["all_frames_visually_healthy"]
                and len(pulled_shots) == len(EXPECTED_WAVE20_MILESTONES)
            )
            rec_entry: Dict[str, Any] = {
                "slot_id": str(slot.get("slot_id") or f"{plat}_{wave9.slugify(dkey)}"),
                "platform": plat,
                "form_factor": str(slot.get("form_factor") or infer_platform_and_form_factor(dkey)[1]),
                "device_group": str(slot.get("device_group") or f"wave20_continuous_{plat}"),
                "role": str(slot.get("role") or dkey),
                "device_key": dkey,
                "device": dkey.rsplit("-", 1)[0] if "-" in dkey else dkey,
                "os_version": dkey.rsplit("-", 1)[1] if "-" in dkey else "",
                "build_id": build_id,
                "session_id": sid,
                "dashboard_url": dash_url,
                "session_status": sess_status,
                "status": "passed" if all_ok else sess_status,
                "passed": tc_pass if tcs else (1 if sess_status == "passed" else 0),
                "failed": (len(tcs) - tc_pass) if tcs else (0 if sess_status == "passed" else 1),
                "total_tests": len(tcs) if tcs else 1,
                "receipt_found": parsed["receipt_found"],
                "zero_egress_verified": parsed["zero_egress_verified"],
                "all_wave20_assertions_verified": parsed["all_wave20_assertions_verified"],
                "cta_bright_green_pixels": parsed.get("cta_bright_green_pixels"),
                "day_night_luma_delta": parsed.get("day_night_luma_delta"),
                "bottom_strip_std_luma": parsed.get("bottom_strip_std_luma"),
                "composable_max_header_btn_height": parsed.get("composable_max_header_btn_height"),
                "endpoint_tier_label": parsed.get("endpoint_tier_label"),
                "named_wave20_frames_count": len(pulled_shots),
                "healthy_frames_count": vis_result["healthy_frames_count"],
                "all_frames_visually_healthy": vis_result["all_frames_visually_healthy"],
                "visual_integrity": vis_result,
                "violations": list(parsed.get("violations") or []) + list(vis_result.get("defect_codes") or []),
                "screenshot_paths": [str(p) for p in sorted(pulled_shots)],
            }
            (dev_dir / "parsed_receipt.json").write_text(
                wave12.sanitize_text(json.dumps(rec_entry, indent=2), user, key) + newline,
                encoding="utf-8",
            )
            records.append(rec_entry)

    return app_url, suite_url, builds, records, video_manifests


def build_wave20_summary(
    *,
    mode: str,
    batch_size: int,
    records: Sequence[Mapping[str, Any]],
    builds: Sequence[Mapping[str, Any]],
    suite_visual_audit: Optional[Mapping[str, Any]] = None,
    coverage_plan: Optional[Mapping[str, Any]] = None,
) -> Dict[str, Any]:
    """Build honest structured Wave 20 continuous new-device summary (`AGENTS.md` Rule 3)."""
    ts = dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    tot = len(records)
    passing = sum(
        1
        for r in records
        if r.get("session_status") == "passed"
        and r.get("zero_egress_verified") is True
        and r.get("all_wave20_assertions_verified") is True
        and r.get("all_frames_visually_healthy") is True
        and int(r.get("named_wave20_frames_count") or 0) == len(EXPECTED_WAVE20_MILESTONES)
    )
    zero_eg = sum(1 for r in records if r.get("zero_egress_verified") is True)
    total_shots = sum(int(r.get("named_wave20_frames_count") or 0) for r in records)
    healthy_shots = sum(int(r.get("healthy_frames_count") or 0) for r in records)

    if mode == "dry_run":
        trust_state = "dry_run_plan_only"
    elif tot > 0 and passing == tot:
        trust_state = "live_real_device_ui_and_visual_contract_verified"
    elif passing > 0:
        trust_state = "partial_real_device_ui_and_visual_contract_verified"
    else:
        trust_state = "failed_or_unverified"

    honest_gaps = (
        list((coverage_plan.get("catalog_summary") or {}).get("honest_catalog_gaps") or [])
        if isinstance(coverage_plan, Mapping)
        else []
    )
    sessions_summary: List[Dict[str, Any]] = []
    tot_executed = 0
    tot_passed = 0
    tot_failed = 0
    for r in records:
        st = str(r.get("session_status") or r.get("status") or "").lower()
        assertions_map = r.get("assertions")
        bool_vals = (
            [v for v in assertions_map.values() if isinstance(v, bool)]
            if isinstance(assertions_map, Mapping)
            else []
        )
        viol_cnt = len(r.get("violations") or [])
        if bool_vals:
            ex_c = len(bool_vals)
            false_c = sum(1 for v in bool_vals if v is False)
            if st == "passed" and viol_cnt == 0 and false_c == 0 and r.get("all_wave20_assertions_verified") is True:
                pa_c, fa_c = ex_c, 0
            else:
                fa_c = max(1, false_c, min(ex_c, viol_cnt))
                pa_c = max(0, ex_c - fa_c)
        else:
            ex_c, pa_c, fa_c = 0, 0, (1 if st == "failed" else 0)
        tot_executed += ex_c
        tot_passed += pa_c
        tot_failed += fa_c
        sessions_summary.append(
            {
                "device_key": r.get("device_key"),
                "platform": r.get("platform"),
                "session_id": r.get("session_id"),
                "status": r.get("session_status") or r.get("status"),
                "executed_tests": ex_c,
                "passed_tests": pa_c,
                "failed_tests": fa_c,
            }
        )

    return {
        "schema_version": SCHEMA_VERSION,
        "suite": SUITE_NAME,
        "generated_at_utc": ts,
        "mode": mode,
        "execution_scope": "ui_and_visual_contract_only_no_bundled_gguf_live_inference",
        "trust_state": trust_state,
        "executed_tests": tot_executed,
        "passed_tests": tot_passed,
        "failed_tests": tot_failed,
        "batch_size": batch_size,
        "expected_milestones_per_device": len(EXPECTED_WAVE20_MILESTONES),
        "expected_milestones": list(EXPECTED_WAVE20_MILESTONES),
        "devices_total": tot,
        "devices_fully_verified": passing,
        "devices_passing": passing,
        "devices_zero_egress_verified": zero_eg,
        "total_screenshots_pulled": total_shots,
        "total_visually_healthy_screenshots": healthy_shots,
        "honest_catalog_gaps": honest_gaps,
        "suite_visual_audit_verdict": (
            suite_visual_audit.get("verdict") if isinstance(suite_visual_audit, Mapping) else None
        ),
        "builds": list(builds),
        "sessions": sessions_summary,
        "devices": list(records),
    }


def render_wave20_master_board(
    device_records: Sequence[Mapping[str, Any]],
    output_path: pathlib.Path,
    *,
    mode: str,
    timestamp_utc: Optional[str] = None,
) -> Dict[str, Any]:
    """Compose pure-Python stdlib 8-column PNG contact sheet (`wave20_continuous_master_board.png`)."""
    ts = timestamp_utc or dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%d %H:%M UTC")
    cols_per_device = len(EXPECTED_WAVE20_MILESTONES)
    tile_w, tile_h = 220, 360
    pad_x, pad_y = 14, 16
    row_header_h = 44
    row_h = row_header_h + tile_h + 36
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
    expected_total_frames = len(device_records) * cols_per_device
    title_str = (
        f"SELFWARE WAVE 20 CONTINUOUS REAL-DEVICE VISUAL BOARD: "
        f"{len(device_records)} DEVICES ({expected_total_frames} FRAMES)"
    )
    c.draw_text(
        margin_x + 18,
        30,
        title_str,
        fg,
        scale=2,
        max_px=width - 80,
    )
    pass_cnt = sum(
        1
        for r in device_records
        if str(r.get("session_status") or r.get("status") or "").lower() == "passed"
    )
    zero_cnt = sum(1 for r in device_records if r.get("zero_egress_verified"))
    total_shots = sum(
        len([p for p in (r.get("screenshot_paths") or []) if pathlib.Path(p).is_file()])
        for r in device_records
    )
    sub = (
        f"MODE: {mode.upper()} | {pass_cnt}/{len(device_records)} PASS | "
        f"FRAMES: {total_shots}/{expected_total_frames} | "
        f"0 B EGRESS: {zero_cnt}/{len(device_records)} | {ts}"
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
        st = str(rec.get("session_status") or rec.get("status") or "planned").upper()
        st_col = green if st == "PASSED" else (rose if st == "FAILED" else amber)
        luma_delta = rec.get("day_night_luma_delta")
        luma_str = f" | D-N dLUMA={luma_delta}" if luma_delta is not None else ""
        c.draw_text(
            margin_x + 16,
            ry + 14,
            f"{plat} ({ff}) | {dev_label}{luma_str}",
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
            f"{st} | {len(shots)}/{cols_per_device} PNGS | {eg_txt}",
            st_col,
            scale=2,
            max_px=404,
        )

        by_stem = {sp.stem.lower(): sp for sp in shots}
        for col_idx, expected_name in enumerate(EXPECTED_WAVE20_MILESTONES):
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
            short_label = expected_name.replace("_v0920_", "_")
            c.draw_text(
                tx + 6,
                ty + tile_h + 10,
                short_label,
                muted,
                scale=1,
                max_px=tile_w - 12,
            )

    c.draw_text(
        margin_x,
        height - 30,
        f"SCHEMA {SCHEMA_VERSION} | BATCH_SIZE <= {MAX_CONCURRENT_SESSIONS} | 8 WAVE-20 MILESTONES | 0 B EGRESS",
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


def render_wave20_report_markdown(summary: Mapping[str, Any]) -> str:
    """Render honest Markdown report for Wave 20 continuous new-device verification."""
    lines: List[str] = [
        "# BrowserStack Wave 20 — Continuous New-Device Verification & Visual Integrity Report",
        "",
        f"- **Generated (UTC)**: `{summary.get('generated_at_utc')}`",
        f"- **Trust State**: `{summary.get('trust_state')}`",
        f"- **Execution Scope**: `{summary.get('execution_scope')}`",
        f"- **Devices Fully Verified (8/8 Milestones + 0 Visual Defects + 0 B Egress)**: "
        f"`{summary.get('devices_fully_verified')}/{summary.get('devices_total')}`",
        f"- **Screenshots Visually Healthy**: "
        f"`{summary.get('total_visually_healthy_screenshots')}/{summary.get('total_screenshots_pulled')}`",
        "",
        "## Per-Device Real-Hardware Matrix",
        "",
        "| Device | Platform | Status | 0 B Egress | Wave 20 Assertions | Healthy Frames | Green CTA Px | Day-Night ΔLuma |",
        "|---|---|---|---|---|---|---|---|",
    ]
    for rec in summary.get("devices") or []:
        if not isinstance(rec, Mapping):
            continue
        lines.append(
            f"| `{rec.get('device_key')}` | `{rec.get('platform')}` | "
            f"`{rec.get('status')}` | `{rec.get('zero_egress_verified')}` | "
            f"`{rec.get('all_wave20_assertions_verified')}` | "
            f"`{rec.get('healthy_frames_count')}/{rec.get('named_wave20_frames_count')}` | "
            f"`{rec.get('cta_bright_green_pixels')}` | `{rec.get('day_night_luma_delta')}` |"
        )
    gaps = list(summary.get("honest_catalog_gaps") or [])
    if gaps:
        lines.extend(["", "## Honest BrowserStack Catalog Boundaries (`AGENTS.md` Rule 3)", ""])
        for g in gaps:
            lines.append(f"- {g}")
    return "\n".join(lines)


def parse_args(argv: Optional[Sequence[str]] = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dry-run", action="store_true")
    parser.add_argument("--discover-new", action="store_true", help="Auto-select untested devices from live BrowserStack catalog.")
    parser.add_argument("--wave-size", type=int, default=8)
    parser.add_argument("--devices", type=str, default="", help="Comma-separated BrowserStack Device-OS keys.")
    parser.add_argument("--execute-android", action="store_true")
    parser.add_argument("--execute-ios", action="store_true")
    parser.add_argument("--execute-all", action="store_true")
    parser.add_argument("--preserve-passing", action="store_true", default=True)
    parser.add_argument("--no-preserve-passing", dest="preserve_passing", action="store_false")
    parser.add_argument("--no-network-profile", action="store_true")
    parser.add_argument("--batch-size", type=int, default=MAX_CONCURRENT_SESSIONS)
    parser.add_argument("--sample-fps", type=float, default=1.0)
    parser.add_argument("--max-frames", type=int, default=60)
    parser.add_argument("--android-apk", type=pathlib.Path, default=DEFAULT_ANDROID_APK)
    parser.add_argument("--android-test-apk", type=pathlib.Path, default=DEFAULT_ANDROID_TEST_APK)
    parser.add_argument("--ios-ipa", type=pathlib.Path, default=DEFAULT_IOS_IPA)
    parser.add_argument("--ios-runner-zip", type=pathlib.Path, default=DEFAULT_IOS_RUNNER_ZIP)
    parser.add_argument("--android-app-url", type=str, default="")
    parser.add_argument("--android-suite-url", type=str, default="")
    parser.add_argument("--ios-app-url", type=str, default="")
    parser.add_argument("--ios-suite-url", type=str, default="")
    parser.add_argument("--summaries-root", type=pathlib.Path, default=DEFAULT_OUTPUT_DIR.parent)
    parser.add_argument("--output-dir", type=pathlib.Path, default=DEFAULT_OUTPUT_DIR)
    parser.add_argument("--mcp-config", type=pathlib.Path, default=None)
    return parser.parse_args(argv)


def main(argv: Optional[Sequence[str]] = None) -> int:
    args = parse_args(argv)
    batch_size = clamp_batch_size(args.batch_size)
    args.output_dir.mkdir(parents=True, exist_ok=True)
    newline = "\n"

    explicit_keys = [d.strip() for d in str(args.devices or "").split(",") if d.strip()]
    run_android = bool(args.execute_android or args.execute_all)
    run_ios = bool(args.execute_ios or args.execute_all)

    if args.dry_run or not (run_android or run_ios):
        target_keys = explicit_keys or [dk for _, dk in DEFAULT_PRIORITY_NEW_DEVICES[: max(1, args.wave_size)]]
        slots = build_slots_from_device_keys(target_keys, catalog=None, allow_unverified=True)
        dry_recs = [
            {
                "slot_id": s["slot_id"],
                "platform": s["platform"],
                "form_factor": s["form_factor"],
                "device_key": s["resolved_device"],
                "session_status": "planned",
                "status": "planned",
                "zero_egress_verified": False,
                "all_wave20_assertions_verified": False,
                "all_frames_visually_healthy": False,
                "named_wave20_frames_count": 0,
                "healthy_frames_count": 0,
                "screenshot_paths": [],
            }
            for s in slots
        ]
        summary = build_wave20_summary(mode="dry_run", batch_size=batch_size, records=dry_recs, builds=[])
        (args.output_dir / "summary.json").write_text(json.dumps(summary, indent=2) + newline, encoding="utf-8")
        (args.output_dir / "report.md").write_text(render_wave20_report_markdown(summary) + newline, encoding="utf-8")
        return 0

    cfg_paths = (args.mcp_config,) if args.mcp_config else tour.DEFAULT_MCP_CONFIG_PATHS
    user, key = wave12.load_browserstack_credentials(cfg_paths, allow_mcp_fallback=True)
    raw_catalog = planner.fetch_live_catalog(user, key)
    catalog = wave9.parse_devices_catalog(raw_catalog)

    existing_records: Dict[str, Dict[str, Any]] = {}
    existing_builds: List[Dict[str, Any]] = []
    sum_fp = args.output_dir / "summary.json"
    if args.preserve_passing and sum_fp.is_file():
        try:
            prev = json.loads(sum_fp.read_text(encoding="utf-8"))
            for rec in prev.get("devices") or []:
                if (
                    isinstance(rec, dict)
                    and rec.get("device_key")
                    and rec.get("session_status") == "passed"
                    and rec.get("zero_egress_verified") is True
                    and rec.get("all_wave20_assertions_verified") is True
                    and rec.get("all_frames_visually_healthy") is True
                    and int(rec.get("named_wave20_frames_count") or 0) == len(EXPECTED_WAVE20_MILESTONES)
                ):
                    existing_records[wave9.normalize_device_key(str(rec["device_key"]))] = rec
            existing_builds = [b for b in (prev.get("builds") or []) if isinstance(b, dict)]
        except (OSError, ValueError):
            pass

    coverage_plan: Optional[Dict[str, Any]] = None
    if explicit_keys:
        candidate_keys = [
            k for k in explicit_keys if wave9.normalize_device_key(k) not in existing_records
        ]
    elif args.discover_new:
        candidate_keys, coverage_plan = discover_untested_priority_device_keys(
            raw_catalog=raw_catalog,
            summaries_roots=[args.summaries_root],
            wave_size=max(1, int(args.wave_size)),
            already_verified_keys=list(existing_records.keys()),
        )
    else:
        candidate_keys = [
            dk
            for plat, dk in DEFAULT_PRIORITY_NEW_DEVICES
            if ((plat == "android" and run_android) or (plat == "ios" and run_ios))
            and wave9.normalize_device_key(dk) not in existing_records
        ][: max(1, int(args.wave_size))]

    resolved_slots = build_slots_from_device_keys(candidate_keys, catalog=catalog, allow_unverified=False)
    new_builds: List[Dict[str, Any]] = []
    new_records: List[Dict[str, Any]] = []

    if run_android and any(s["platform"] == "android" for s in resolved_slots):
        _, _, b_a, r_a, _ = execute_wave20_platform(
            platform="android",
            app_artifact=args.android_apk,
            test_artifact=args.android_test_apk,
            resolved_slots=resolved_slots,
            output_dir=args.output_dir,
            user=user,
            key=key,
            batch_size=batch_size,
            omit_network_profile=bool(args.no_network_profile),
            sample_fps=args.sample_fps,
            max_frames=args.max_frames,
            preuploaded_app_url=args.android_app_url,
            preuploaded_suite_url=args.android_suite_url,
        )
        new_builds.extend(b_a)
        new_records.extend(r_a)

    if run_ios and any(s["platform"] == "ios" for s in resolved_slots):
        _, _, b_i, r_i, _ = execute_wave20_platform(
            platform="ios",
            app_artifact=args.ios_ipa,
            test_artifact=args.ios_runner_zip,
            resolved_slots=resolved_slots,
            output_dir=args.output_dir,
            user=user,
            key=key,
            batch_size=batch_size,
            omit_network_profile=bool(args.no_network_profile),
            sample_fps=args.sample_fps,
            max_frames=args.max_frames,
            preuploaded_app_url=args.ios_app_url,
            preuploaded_suite_url=args.ios_suite_url,
        )
        new_builds.extend(b_i)
        new_records.extend(r_i)

    merged_records = dict(existing_records)
    for rec in new_records:
        merged_records[wave9.normalize_device_key(str(rec["device_key"]))] = rec
    ordered_records = list(merged_records.values())

    render_wave20_master_board(
        ordered_records,
        args.output_dir / MASTER_BOARD_FILENAME,
        mode="live",
    )

    prelim_summary = build_wave20_summary(
        mode="live",
        batch_size=batch_size,
        records=ordered_records,
        builds=existing_builds + new_builds,
        coverage_plan=coverage_plan,
    )
    (args.output_dir / "summary.json").write_text(
        wave12.sanitize_text(json.dumps(prelim_summary, indent=2), user, key) + newline,
        encoding="utf-8",
    )

    suite_audit = vis_audit.audit_browserstack_suite_dir(args.output_dir)
    (args.output_dir / VISUAL_AUDIT_FILENAME).write_text(
        wave12.sanitize_text(json.dumps(suite_audit, indent=2), user, key) + newline,
        encoding="utf-8",
    )

    final_summary = build_wave20_summary(
        mode="live",
        batch_size=batch_size,
        records=ordered_records,
        builds=existing_builds + new_builds,
        suite_visual_audit=suite_audit,
        coverage_plan=coverage_plan,
    )
    (args.output_dir / "summary.json").write_text(
        wave12.sanitize_text(json.dumps(final_summary, indent=2), user, key) + newline,
        encoding="utf-8",
    )
    (args.output_dir / "report.md").write_text(
        wave12.sanitize_text(render_wave20_report_markdown(final_summary), user, key) + newline,
        encoding="utf-8",
    )

    print(
        f"[complete] trust_state={final_summary['trust_state']} "
        f"verified={final_summary['devices_fully_verified']}/{final_summary['devices_total']} "
        f"healthy_pngs={final_summary['total_visually_healthy_screenshots']}/{final_summary['total_screenshots_pulled']} "
        f"0B_egress={final_summary['devices_zero_egress_verified']}/{final_summary['devices_total']}",
        flush=True,
    )
    return 0 if final_summary["trust_state"] == "live_real_device_ui_and_visual_contract_verified" else 1


if __name__ == "__main__":
    raise SystemExit(main())
