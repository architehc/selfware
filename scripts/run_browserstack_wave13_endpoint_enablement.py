#!/usr/bin/env python3
"""BrowserStack Wave 13 Live Real-Device Verification: Endpoint & Local-Stack Enablement
Studio (`EE1..EE6`) + `P1..P4` Real-Device Visual Polish Verification.

Installs and verifies the rebuilt Selfware Substrate App (Android APK + iOS/iPadOS IPA) across
4 targeted physical BrowserStack devices (`batch_size <= 2`, `0 B` ambient cloud egress):
  - Android (`Wave13EndpointEnablementAndPolishInstrumentedTest`):
      1. `android_s21_360dp_p3_scrim`: `Samsung Galaxy S21-12.0` (`360dp` floor + 3-button nav
         verifying `P3` opaque edge-to-edge safe-area scrim, `P2` >=3.0:1 Dual-Ring contrast,
         and all 4 Endpoint & Local-Stack Enablement Studio cards).
      2. `android_pixel9_pro_enablement`: `Google Pixel 9 Pro-15.0` (Android 15 OLED flagship
         verifying Multi-Tier Endpoint Radar, Local Stack Spawner, OpenRouter ZDR Airlock,
         `selfware.toml` 1-tap rollback, and `TrafficStats` `0 B` TX).
  - iOS / iPadOS (`Wave13EndpointEnablementAndIpadFullPixelUITests`):
      3. `ios_iphone16e_375pt_p2_p4`: `iPhone 16e-18` (`375pt` HIG `>=44pt` touch targets,
         `P2` >=3.0:1 Dual-Ring track, `P4` horizontal rail cue, and Enablement Studio).
      4. `ipados_air13_p1_full_pixel`: `iPad Air 13 2025-18` (`13"` `1024x1366pt` M3 tablet
         verifying `P1` `.presentationSizing(.page)` wide sheet layout & 2-column Bento
         Endpoint & Local-Stack Enablement Studio).

100% Python 3.9+ standard-library only (`--without-pip` bare-venv safe).
In-memory credentials only; zero secret persistence.
"""
from __future__ import annotations

import argparse
from dataclasses import asdict
import datetime as dt
import json
import pathlib
import sys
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

SCHEMA_VERSION = "selfware-bs-wave13-endpoint-enablement-and-polish/1.0"
SUITE_NAME = "browserstack_wave13_endpoint_enablement_and_polish"
RECEIPT_MARKER = "SELFWARE_WAVE13_ENABLEMENT_RECEIPT:"
MAX_CONCURRENT_SESSIONS = 2

DEFAULT_ANDROID_APK = wave12.DEFAULT_ANDROID_APK
DEFAULT_ANDROID_TEST_APK = wave12.DEFAULT_ANDROID_TEST_APK
DEFAULT_IOS_IPA = pathlib.Path("/tmp/sw-wave13-ios-pkg/SelfwareSubstrate-ios-arm64.ipa")
DEFAULT_IOS_RUNNER_ZIP = pathlib.Path(
    "/tmp/sw-wave13-ios-pkg/SelfwareSubstrateRealDeviceUITests-Runner.zip"
)
DEFAULT_OUTPUT_DIR = pathlib.Path(
    "/Users/ivo/.gemini/antigravity-cli/brain/90e50ec0-cd2a-463e-95e5-3560cbc1c639/"
    "browserstack_wave13_endpoint_enablement"
)

ANDROID_TEST_CLASSES: Tuple[str, ...] = (
    "design.selfware.substrate.Wave13EndpointEnablementAndPolishInstrumentedTest",
)
IOS_ONLY_TESTING: Tuple[str, ...] = (
    "SelfwareSubstrateRealDeviceUITests/Wave13EndpointEnablementAndIpadFullPixelUITests",
)

WAVE13_SLOTS: Tuple[tour.TourDeviceSlot, ...] = (
    tour.TourDeviceSlot(
        slot_id="android_s21_360dp_p3_scrim",
        platform="android",
        device_group="dg7_android_flagship_vulkan",
        role="Samsung Galaxy S21 360dp Android 12 — P3 3-Button Nav Scrim + Enablement + Kaleido + Nano Banana",
        form_factor="phone",
        preferred="Samsung Galaxy S21-12.0",
        fallbacks=("Samsung Galaxy S22-12.0", "Samsung Galaxy S23-13.0"),
        min_os_major=12,
    ),
    tour.TourDeviceSlot(
        slot_id="android_pixel9_pro_enablement",
        platform="android",
        device_group="dg7_android_flagship_vulkan",
        role="Google Pixel 9 Pro Android 15 — Endpoint Radar, Spawner, Kaleido Day/Night & Nano Banana",
        form_factor="phone",
        preferred="Google Pixel 9 Pro-15.0",
        fallbacks=("Google Pixel 8-14.0", "Google Pixel 7 Pro-13.0"),
        min_os_major=13,
    ),
    tour.TourDeviceSlot(
        slot_id="android_s24_ultra_qhd_flagship",
        platform="android",
        device_group="dg7_android_flagship_vulkan",
        role="Samsung Galaxy S24 Ultra Android 14 — QHD+ Snapdragon Flagship Enablement, Kaleido & Nano Banana",
        form_factor="phone",
        preferred="Samsung Galaxy S24 Ultra-14.0",
        fallbacks=("OnePlus 12R-14.0", "Google Pixel 8-14.0"),
        min_os_major=14,
    ),
    tour.TourDeviceSlot(
        slot_id="android_tab_a9_plus_bento",
        platform="android",
        device_group="dg5_android_floor_tablet",
        role="Samsung Galaxy Tab A9 Plus Android 14 — Wide Tablet 2-Column Bento Enablement & Kaleido Folio Spread",
        form_factor="tablet",
        preferred="Samsung Galaxy Tab A9 Plus-14.0",
        fallbacks=("Samsung Galaxy Tab S9-13.0", "Samsung Galaxy Tab S8-12.0"),
        min_os_major=12,
    ),
    tour.TourDeviceSlot(
        slot_id="ios_iphone16e_375pt_p2_p4",
        platform="ios",
        device_group="dg2_ios_mid_iphone",
        role="Compact 375pt iPhone 16e iOS 18 — P2 >=3.0:1 Dual-Ring + HIG >=44pt Enablement, Kaleido & Nano Banana",
        form_factor="phone",
        preferred="iPhone 16e-18",
        fallbacks=("iPhone 15-17", "iPhone 14-16"),
        min_os_major=16,
    ),
    tour.TourDeviceSlot(
        slot_id="ios_iphone16_pro_dynamic_island",
        platform="ios",
        device_group="dg3_ios_flagship_sme2",
        role="iPhone 16 iOS 18 Dynamic Island — Enablement, Kaleido Day/Night & Nano Banana Kinetic Wait-Screens",
        form_factor="phone",
        preferred="iPhone 16-18",
        fallbacks=("iPhone 15-17", "iPhone 14 Pro-16"),
        min_os_major=16,
    ),
    tour.TourDeviceSlot(
        slot_id="ios_iphone15_pro_max_ios17",
        platform="ios",
        device_group="dg3_ios_flagship_sme2",
        role="iPhone 15 Pro Max iOS 17 — Large 430pt iOS 17 Compatibility across Enablement, Kaleido & Nano Banana",
        form_factor="phone",
        preferred="iPhone 15 Pro Max-17",
        fallbacks=("iPhone 15 Plus-17", "iPhone 14 Pro Max-16"),
        min_os_major=16,
    ),
    tour.TourDeviceSlot(
        slot_id="ipados_air13_p1_full_pixel",
        platform="ios",
        device_group="dg4_ios_pro_tablet_m5",
        role="13in iPad Air 13 2025 iPadOS 18 — P1 .presentationSizing(.page) Wide 2-Column Bento Enablement & Kaleido",
        form_factor="tablet",
        preferred="iPad Air 13 2025-18",
        fallbacks=("iPad Pro 13 2025-26", "iPad 10th-16"),
        min_os_major=16,
    ),
)


def build_wave13_payload(
    *,
    platform: str,
    devices: Sequence[str],
    app_url: str,
    test_suite_url: str,
    network_profile: Optional[str] = "airplane-mode",
    batch_index: int = 1,
) -> Dict[str, Any]:
    plat = platform.strip().lower()
    if plat not in ("android", "ios"):
        raise ValueError(f"Unsupported platform: {platform}")
    capped = list(devices)[:MAX_CONCURRENT_SESSIONS]
    if not capped:
        raise ValueError(f"At least one {plat} device is required.")
    has_ipad = plat == "ios" and any("ipad" in d.lower() for d in capped)
    resolved_net = None if (network_profile is None or has_ipad) else rw.normalize_network_profile_for_platform(network_profile, plat)

    env_params: Dict[str, str] = {
        "SELFWARE_QA_PROFILE": "wave13_endpoint_enablement_and_polish",
        "SELFWARE_REQUIRE_ZERO_EGRESS": "1",
        "SELFWARE_SIM_SHEET": "endpoint_enablement",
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
        "project": f"Selfware-v0.9.17-Wave13Enablement-{plat.upper()}",
        "buildTag": f"wave13-endpoint-enablement-{plat}-b{batch_index}",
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


def parse_wave13_logs(log_texts: Sequence[str]) -> Dict[str, Any]:
    combined = "\n".join(t for t in log_texts if t)
    receipts = wave9.extract_balanced_json_after(combined, RECEIPT_MARKER)
    traffic_deltas = [int(m.group(1)) for m in wave9.TRAFFICSTATS_RE.finditer(combined)]

    violations: List[str] = []
    egress_vals: List[int] = list(traffic_deltas)
    for td in traffic_deltas:
        if td > 0:
            violations.append(f"Non-zero TrafficStats UID TX delta={td} B")

    enablement_verified = False
    for r in receipts:
        if not isinstance(r, dict):
            continue
        ce = r.get("cloud_egress_bytes")
        if isinstance(ce, (int, float)):
            egress_vals.append(int(ce))
            if int(ce) > 0:
                violations.append(f"Receipt cloud_egress_bytes={ce} B > 0")
        if r.get("zero_egress_verified") is True and not r.get("violations"):
            enablement_verified = True

    has_proof = bool(egress_vals) or any(
        isinstance(r, dict) and r.get("zero_egress_verified") is True for r in receipts
    )
    ambient_egress = max(egress_vals) if egress_vals else (0 if has_proof else None)
    zero_ok = bool(has_proof and (ambient_egress == 0) and not violations)
    return {
        "receipts": receipts,
        "receipts_count": len(receipts),
        "traffic_stats_deltas": traffic_deltas,
        "ambient_egress_bytes": ambient_egress,
        "zero_egress_verified": zero_ok,
        "enablement_verified": enablement_verified,
        "violations": violations,
    }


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
) -> Tuple[List[Dict[str, Any]], List[Dict[str, Any]]]:
    plat = platform.lower()
    api_base = tour.ESPRESSO_API if plat == "android" else tour.XCUITEST_API
    plat_slots = [s for s in resolved_slots if s.get("platform") == plat and s.get("resolved_device")]
    if not plat_slots:
        return [], []

    print(f"[upload] {app_artifact.name} ({app_artifact.stat().st_size / 1048576:.1f} MiB) -> app", flush=True)
    app_url = wave9._upload_bs_file(api_base, "app", app_artifact, "app_url", user, key)
    print(f"[upload] {test_artifact.name} ({test_artifact.stat().st_size / 1048576:.1f} MiB) -> test-suite", flush=True)
    suite_url = wave9._upload_bs_file(api_base, "test-suite", test_artifact, "test_suite_url", user, key)

    # Separate iPhones from iPads so iPhones keep hardware no-network while iPad runs without 422
    batches: List[List[Mapping[str, Any]]] = []
    if plat == "ios":
        phones = [s for s in plat_slots if "ipad" not in str(s["resolved_device"]).lower()]
        tablets = [s for s in plat_slots if "ipad" in str(s["resolved_device"]).lower()]
        for grp in (phones, tablets):
            for i in range(0, len(grp), batch_size):
                batches.append(grp[i : i + batch_size])
    else:
        for i in range(0, len(plat_slots), batch_size):
            batches.append(plat_slots[i : i + batch_size])

    builds: List[Dict[str, Any]] = []
    records: List[Dict[str, Any]] = []

    for b_idx, batch_slots in enumerate(batches, 1):
        devs = [str(s["resolved_device"]) for s in batch_slots]
        print(f"[launch] {plat} batch {b_idx}/{len(batches)}: {devs}", flush=True)
        cur_net: Optional[str] = None if any("ipad" in d.lower() for d in devs) else "airplane-mode"
        fallbacks: List[str] = []
        build_id: Optional[str] = None
        used_payload: Dict[str, Any] = {}

        for _ in range(4):
            payload = build_wave13_payload(
                platform=plat,
                devices=devs,
                app_url=app_url,
                test_suite_url=suite_url,
                network_profile=cur_net,
                batch_index=b_idx,
            )
            code, body = wave9._curl_call("POST", f"{api_base}/build", user, key, json_body=payload, timeout=120)
            resp = json.loads(body) if body.strip() else {}
            if code in (200, 201) and resp.get("build_id"):
                build_id = str(resp["build_id"])
                used_payload = payload
                break
            clean_err = wave12.sanitize_text(body, user, key).replace("\n", " ")[:160]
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
            raise RuntimeError(f"Failed to start BrowserStack {plat} Wave 13 build for {devs}")

        print(f"[poll]   {plat} batch {b_idx} build_id={build_id}", flush=True)
        t0 = time.time()
        build_json: Dict[str, Any] = {}
        while True:
            time.sleep(10)
            _, bs_body = wave9._curl_call("GET", f"{api_base}/builds/{build_id}", user, key, timeout=60)
            build_json = json.loads(bs_body) if bs_body.strip() else {}
            st = str(build_json.get("status", "")).lower()
            if st in ("passed", "failed", "error", "timedout", "done"):
                break
            if time.time() - t0 > 1200:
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

            detail: Dict[str, Any] = {}
            if sid:
                cd, dbody = wave9._curl_call("GET", f"{api_base}/builds/{build_id}/sessions/{sid}", user, key, timeout=90)
                detail = json.loads(dbody) if cd == 200 and dbody.strip() else {}
                (dev_dir / "session_detail.json").write_text(
                    wave12.sanitize_text(json.dumps(detail, indent=2), user, key) + "\n", encoding="utf-8"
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

            log_texts = wave9._collect_session_logs(api_base, plat, build_id, sid, detail, tcs, dev_dir, user, key)
            parsed = parse_wave13_logs(log_texts)
            if not parsed["zero_egress_verified"] or not parsed["enablement_verified"] or parsed["violations"]:
                sess_status = "failed"

            pulled_shots: List[pathlib.Path] = []
            video_url = detail.get("video") or detail.get("video_url")
            direct_urls: List[str] = []
            for tc in tcs:
                if not video_url and isinstance(tc.get("video"), str):
                    video_url = tc["video"].split("#")[0]
                if isinstance(tc.get("screenshots"), list):
                    for su in tc["screenshots"]:
                        if isinstance(su, str) and su.startswith("http"):
                            direct_urls.append(su)

            if isinstance(video_url, str) and video_url.startswith("http"):
                video_url = video_url.split("#")[0]
                mp4_path = dev_dir / "session_video.mp4"
                got_mp4 = False
                for _ in range(5):
                    if wave9._download_asset(video_url, mp4_path, user, key) and mp4_path.stat().st_size >= 4096:
                        got_mp4 = True
                        break
                    time.sleep(3.5)
                if got_mp4:
                    dur = wave9._probe_video_duration(mp4_path)
                    recs_m = list(parsed.get("receipts") or [])
                    if any(r.get("milestones") for r in recs_m):
                        pulled_shots.extend(
                            wave9.extract_aligned_milestone_frames(mp4_path, tcs, recs_m, shots_dir, dur)
                        )
                    if len(pulled_shots) < 4 and dur > 0.5:
                        pulled_shots.extend(
                            ifc._extract_evenly_spaced_video_frames(mp4_path, tcs, shots_dir, dur, num_frames=6)
                        )
            for idx_u, su in enumerate(direct_urls[:8], 1):
                sp = shots_dir / f"bs_xcuitest_attachment_{idx_u:02d}.png"
                if wave9._download_asset(su, sp, user, key) and sp.stat().st_size >= 1024:
                    pulled_shots.append(sp)

            audits = [tour.analyze_frame_visual_health(p) for p in pulled_shots]
            records.append(
                {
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
                    "zero_egress_verified": parsed["zero_egress_verified"],
                    "enablement_verified": parsed["enablement_verified"],
                    "ambient_egress_bytes": parsed["ambient_egress_bytes"],
                    "receipts": parsed["receipts"],
                    "violations": parsed["violations"],
                    "screenshot_paths": [str(p) for p in pulled_shots],
                    "screenshot_audits": audits,
                    "healthy_frames_count": sum(1 for a in audits if a.get("non_blank_healthy")),
                }
            )

    return builds, records


def main(argv: Optional[Sequence[str]] = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dry-run", action="store_true")
    parser.add_argument("--execute-android", action="store_true")
    parser.add_argument("--execute-ios", action="store_true")
    parser.add_argument("--execute-all", action="store_true")
    parser.add_argument("--preserve-passing", action="store_true")
    parser.add_argument("--batch-size", type=int, default=2)
    parser.add_argument("--android-apk", type=pathlib.Path, default=DEFAULT_ANDROID_APK)
    parser.add_argument("--android-test-apk", type=pathlib.Path, default=DEFAULT_ANDROID_TEST_APK)
    parser.add_argument("--ios-ipa", type=pathlib.Path, default=DEFAULT_IOS_IPA)
    parser.add_argument("--ios-runner-zip", type=pathlib.Path, default=DEFAULT_IOS_RUNNER_ZIP)
    parser.add_argument("--output-dir", type=pathlib.Path, default=DEFAULT_OUTPUT_DIR)
    args = parser.parse_args(argv)

    batch_size = max(1, min(MAX_CONCURRENT_SESSIONS, int(args.batch_size)))
    args.output_dir.mkdir(parents=True, exist_ok=True)
    run_android = bool(args.execute_android or args.execute_all)
    run_ios = bool(args.execute_ios or args.execute_all)

    if args.dry_run or not (run_android or run_ios):
        resolved_dry = [
            {
                "slot_id": s.slot_id,
                "platform": s.platform,
                "role": s.role,
                "form_factor": s.form_factor,
                "device_group": s.device_group,
                "requested_device": s.preferred,
                "resolved_device": s.preferred,
                "resolution_status": "dry_run_preferred",
            }
            for s in WAVE13_SLOTS
        ]
        summary = {
            "schema_version": SCHEMA_VERSION,
            "suite": SUITE_NAME,
            "mode": "dry_run",
            "trust_state": "dry_run_plan_only",
            "concurrency_limit": batch_size,
            "devices_total": len(resolved_dry),
            "device_resolution": resolved_dry,
        }
        (args.output_dir / "summary.json").write_text(json.dumps(summary, indent=2) + "\n", encoding="utf-8")
        return 0

    user, key = wave12.load_browserstack_credentials(tour.DEFAULT_MCP_CONFIG_PATHS, allow_mcp_fallback=True)
    catalog, catalog_source = wave9.fetch_devices_live(user, key)

    existing_records: Dict[str, Dict[str, Any]] = {}
    existing_builds: List[Dict[str, Any]] = []
    sum_fp = args.output_dir / "summary.json"
    if args.preserve_passing and sum_fp.is_file():
        prev = json.loads(sum_fp.read_text(encoding="utf-8"))
        existing_builds = list(prev.get("builds") or [])
        for r in prev.get("devices") or []:
            if (
                r.get("slot_id")
                and r.get("session_status") == "passed"
                and r.get("zero_egress_verified")
                and r.get("enablement_verified")
            ):
                existing_records[str(r["slot_id"])] = r

    selected = [
        s
        for s in WAVE13_SLOTS
        if ((s.platform == "android" and run_android) or (s.platform == "ios" and run_ios))
        and s.slot_id not in existing_records
    ]
    resolved = tour.resolve_device_slots(selected, catalog, allow_unverified=False)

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
        )
        new_builds.extend(b_i)
        new_records.extend(r_i)

    merged_by_slot = dict(existing_records)
    for r in new_records:
        merged_by_slot[str(r["slot_id"])] = r
    ordered_recs = [merged_by_slot[s.slot_id] for s in WAVE13_SLOTS if s.slot_id in merged_by_slot]

    passing = sum(1 for r in ordered_recs if r.get("session_status") == "passed")
    zero_eg = sum(1 for r in ordered_recs if r.get("zero_egress_verified"))
    frames = sum(len(r.get("screenshot_paths") or []) for r in ordered_recs)
    all_ok = len(ordered_recs) > 0 and passing == len(ordered_recs) and zero_eg == len(ordered_recs)
    trust = "live_real_device_verified" if all_ok else "live_partial_or_failed"

    summary = {
        "schema_version": SCHEMA_VERSION,
        "suite": SUITE_NAME,
        "timestamp_utc": dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "mode": "live",
        "trust_state": trust,
        "catalog_source": catalog_source,
        "concurrency_limit": batch_size,
        "devices_total": len(ordered_recs),
        "devices_passing": passing,
        "devices_zero_egress_verified": zero_eg,
        "all_devices_zero_egress_verified": len(ordered_recs) > 0 and zero_eg == len(ordered_recs),
        "total_screenshots_pulled": frames,
        "builds": existing_builds + new_builds,
        "devices": ordered_recs,
    }
    (args.output_dir / "summary.json").write_text(
        wave12.sanitize_text(json.dumps(summary, indent=2), user, key) + "\n",
        encoding="utf-8",
    )
    print(f"[complete] trust_state={trust} {passing}/{len(ordered_recs)} PASS | frames={frames} | 0 B egress {zero_eg}/{len(ordered_recs)}")
    return 0 if all_ok else 1


if __name__ == "__main__":
    raise SystemExit(main())
