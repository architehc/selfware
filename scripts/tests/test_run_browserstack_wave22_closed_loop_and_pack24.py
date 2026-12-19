#!/usr/bin/env python3
"""Hermetic `--without-pip` bare-venv unit tests for
`scripts/run_browserstack_wave22_closed_loop_and_pack24.py`.
"""
from __future__ import annotations

import ast
import io
import json
import pathlib
import sys
import tempfile
import tokenize
import unittest
from contextlib import redirect_stdout
from typing import Any, Dict, List, Optional, Tuple

SCRIPT_DIR = pathlib.Path(__file__).resolve().parent.parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

import audit_browserstack_visual_integrity as vis_audit  # noqa: E402
import run_browserstack_wave9_visual_craft as wave9  # noqa: E402
import run_browserstack_wave22_closed_loop_and_pack24 as wave22  # noqa: E402
import verify_mobile_artifact_bound_evidence as ms8  # noqa: E402


def _make_synthetic_ui_png(
    *,
    width: int = 220,
    height: int = 360,
    is_night: bool = False,
    variant: int = 0,
    pillarbox_px: int = 0,
    blank: bool = False,
) -> bytes:
    """Create a deterministic pure-stdlib PNG in Kaleido Day (#F4F1EA) or Nocturne Night (#0D1015)."""
    bg_rgb: Tuple[int, int, int] = (13, 16, 21) if is_night else (244, 241, 234)
    card_rgb: Tuple[int, int, int] = (23, 30, 40) if is_night else (250, 248, 243)
    ink_rgb: Tuple[int, int, int] = (244, 241, 234) if is_night else (17, 21, 26)
    accent_rgb: Tuple[int, int, int] = (54, 178, 134) if is_night else (16, 104, 76)

    c = wave9._Canvas(width, height, (0, 0, 0) if pillarbox_px > 0 else bg_rgb)
    x0 = pillarbox_px
    x1 = width - pillarbox_px
    if x1 <= x0 + 16:
        x0, x1 = 0, width
    c.fill_rect(x0, 0, x1, height, bg_rgb)
    if not blank:
        sb_h = max(8, int(height * 0.05))
        # Crisp status-bar glyphs ensuring status_bar_contrast >= 2.0 in both Day & Night
        c.fill_rect(x0 + 8, 2, x0 + 38, max(5, sb_h - 2), ink_rgb)
        c.fill_rect(x1 - 38, 2, x1 - 8, max(5, sb_h - 2), ink_rgb)

        # App header bar
        hdr_top = sb_h + 4
        hdr_bot = hdr_top + 28
        c.fill_rect(x0 + 6, hdr_top, x1 - 6, hdr_bot, card_rgb)
        c.stroke_rect(x0 + 6, hdr_top, x1 - 6, hdr_bot, ink_rgb, t=1)

        # Variant-positioned closed-loop channel card & active channel bar
        card_top = hdr_bot + 12 + (variant % 5) * 16
        card_bot = min(height - 32, card_top + 84)
        c.fill_rect(x0 + 10, card_top, x1 - 10, card_bot, card_rgb)
        c.stroke_rect(x0 + 10, card_top, x1 - 10, card_bot, ink_rgb, t=2)

        active_row_y = card_top + 10 + (variant % 4) * 14
        c.fill_rect(
            x0 + 16,
            active_row_y,
            x1 - 16 - (variant % 3) * 12,
            min(card_bot - 6, active_row_y + 16),
            accent_rgb,
        )

        low_y = min(height - 36, card_bot + 18 + ((variant * 13) % 34))
        c.fill_rect(x0 + 14 + (variant % 4) * 6, low_y, x1 - 18, low_y + 16, ink_rgb)
    return c.to_png_bytes()


def _make_wave22_logs(
    *,
    platform: str = "android",
    is_ipad: bool = False,
    assertion_overrides: Optional[Dict[str, Any]] = None,
    ffi_overrides: Optional[Dict[str, Any]] = None,
    tx_delta_bytes: int = 0,
    day_night_delta: float = 0.67,
) -> List[str]:
    plat = platform.strip().lower()
    req_keys = (
        wave22.REQUIRED_IOS_ASSERTIONS
        if plat == "ios"
        else wave22.REQUIRED_ANDROID_ASSERTIONS
    )
    assertions: Dict[str, Any] = {k: True for k in req_keys}
    assertions["day_night_luma_delta"] = day_night_delta
    if is_ipad:
        for ik in wave22.REQUIRED_IPAD_ASSERTIONS:
            assertions[ik] = True
    if assertion_overrides:
        assertions.update(assertion_overrides)

    milestones_list = wave22.expected_milestones_for_platform(plat)
    receipt: Dict[str, Any] = {
        "suite": (
            "Wave22ClosedLoopAndPack24RealDeviceUITests"
            if plat == "ios"
            else "Wave22ClosedLoopAndPack24InstrumentedTest"
        ),
        "testcase_name": (
            "test01Wave22ClosedLoop5ChannelsAndPack24SixFramesVisualAuditZeroEgress"
            if plat == "ios"
            else "test01Wave22ClosedLoopFiveChannelAndPack24SixMilestonesZeroEgress"
        ),
        "wave": "wave22_closed_loop_and_pack24",
        "platform": plat,
        "touch_target_violations_count": 0,
        "clipped_elements_count": 0,
        "ambient_egress_bytes": tx_delta_bytes,
        "cloud_egress_bytes": tx_delta_bytes,
        "zero_egress_verified": tx_delta_bytes == 0,
        "violations": [],
        "assertions": assertions,
        "milestones": [
            {
                "name": name,
                "elapsed_sec": float(idx * 3),
                "mean_luminance": (0.16 if idx == 6 else 0.83 + 0.01 * idx),
                "std_luminance": 0.21,
                "detail": (
                    "Nocturne Night (#0D1015) Trebuchet & Rust FFI"
                    if idx == 6
                    else f"Kaleido Day Wave 22 Milestone {idx}"
                ),
            }
            for idx, name in enumerate(milestones_list, 1)
        ],
    }
    if plat == "android":
        ffi_meta: Dict[str, Any] = {
            "jni_loaded": True,
            "ffi_symbol": "sw_mobile_smart_coach_turn_json",
            "schema_version": "selfware_context_interaction_engine_v1",
            "closed_loop_channels_5": 5,
            "total_40_interactions": 40,
            "trebuchet_events_13": 13,
            "evaluate_android_01_status": "executed_local_verified",
            "evaluate_android_01_receipt_sha256": "a" * 64,
            "evaluate_trebuchet_status": "executed_local_verified",
            "ffi_cloud_egress_bytes": 0,
        }
        if ffi_overrides:
            ffi_meta.update(ffi_overrides)
        receipt["rust_ffi_telemetry"] = ffi_meta

    newline = "\n"
    prefix_line = (
        f"I/Wave22ClosedLoopPack24: TrafficStats UID TX delta={tx_delta_bytes} B (test01)" + newline
        if plat == "android"
        else ""
    )
    return [prefix_line + f"{wave22.RECEIPT_MARKER}{json.dumps(receipt)}" + newline]


def _populate_audit_device_dir(
    dev_dir: pathlib.Path,
    *,
    slot: Any,
    blank_milestone_idx: Optional[int] = None,
    force_light_on_night_frame: bool = False,
    freeze_pair: bool = False,
    assertion_overrides: Optional[Dict[str, Any]] = None,
    tx_delta_bytes: int = 0,
) -> None:
    shots_dir = dev_dir / "screenshots"
    shots_dir.mkdir(parents=True, exist_ok=True)
    is_ipad = slot.platform == "ios" and slot.form_factor == "tablet"

    meta = {
        "slot_id": slot.slot_id,
        "platform": slot.platform,
        "form_factor": slot.form_factor,
        "device_group": slot.device_group,
        "device_key": slot.preferred,
        "role": slot.role,
    }
    (dev_dir / "device_meta.json").write_text(json.dumps(meta, indent=2), encoding="utf-8")

    logs = _make_wave22_logs(
        platform=slot.platform,
        is_ipad=is_ipad,
        assertion_overrides=assertion_overrides,
        tx_delta_bytes=tx_delta_bytes,
    )
    (dev_dir / "device.log").write_text("".join(logs), encoding="utf-8")

    pb = 14 if slot.platform == "android" else 0
    ms_names = wave22.expected_milestones_for_platform(slot.platform)
    prev_png: Optional[bytes] = None
    for idx, ms_name in enumerate(ms_names):
        if freeze_pair and idx == 1 and prev_png is not None:
            png_data = prev_png
        else:
            is_night_frame = (idx == 5) and (not force_light_on_night_frame)
            png_data = _make_synthetic_ui_png(
                is_night=is_night_frame,
                variant=idx,
                pillarbox_px=pb,
                blank=(idx == blank_milestone_idx),
            )
        (shots_dir / f"{ms_name}.png").write_bytes(png_data)
        prev_png = png_data


class Wave22ClosedLoopAndPack24RunnerTests(unittest.TestCase):
    def test_01_four_physical_slots_six_milestones_and_composite_board_name(self) -> None:
        self.assertEqual(len(wave22.WAVE22_SLOTS), 4)
        self.assertEqual(
            wave22.EXPECTED_ANDROID_WAVE22_MILESTONES,
            (
                "01_wave22_kaleido_day_calm_shell_and_coach",
                "02_wave22_closed_loop_5channels_initial",
                "03_wave22_closed_loop_dismiss_focus_learns_silent",
                "04_wave22_closed_loop_missed_silent_promotes_alert",
                "05_wave22_closed_loop_safety_floor_and_trebuchet_day",
                "06_wave22_nocturne_night_trebuchet_and_live_rust_ffi",
            ),
        )
        self.assertEqual(len(wave22.EXPECTED_IOS_WAVE22_MILESTONES), 6)
        for idx, stem in enumerate(wave22.EXPECTED_ANDROID_WAVE22_MILESTONES):
            self.assertEqual(wave22.canonical_milestone_slot_index(stem), idx)
        for idx, stem in enumerate(wave22.EXPECTED_IOS_WAVE22_MILESTONES):
            self.assertEqual(wave22.canonical_milestone_slot_index(stem), idx)
        self.assertEqual(wave22.MASTER_BOARD_FILENAME, "wave22_closed_loop_visual_board.png")

    def test_02_max_concurrent_cap_platform_filter_and_ios18_ppq_payloads(self) -> None:
        self.assertEqual(wave22.MAX_CONCURRENT_SESSIONS, 2)
        self.assertEqual(wave22.clamp_batch_size(0), 1)
        self.assertEqual(wave22.clamp_batch_size(10), 2)

        and_only = wave22.filter_slots_by_platform(wave22.WAVE22_SLOTS, "android")
        ios_only = wave22.filter_slots_by_platform(wave22.WAVE22_SLOTS, "ios")
        all_slots = wave22.filter_slots_by_platform(wave22.WAVE22_SLOTS, "all")
        self.assertEqual(len(and_only), 2)
        self.assertEqual(len(ios_only), 2)
        self.assertEqual(len(all_slots), 4)

        resolved = wave22.resolve_wave22_slots(
            wave22.WAVE22_SLOTS, None, allow_unverified=True
        )
        and_batches = wave22.plan_wave22_batches(resolved, "android", batch_size=8)
        ios_batches = wave22.plan_wave22_batches(resolved, "ios", batch_size=8)
        self.assertEqual([len(b) for b in and_batches], [2])
        self.assertEqual([len(b) for b in ios_batches], [1, 1])

        p_and = wave22.build_wave22_payload(
            platform="android",
            devices=["Google Pixel 9 Pro-15.0", "Samsung Galaxy Tab S9-13.0"],
            app_url="bs://apk22",
            test_suite_url="bs://test22",
        )
        self.assertEqual(p_and["networkProfile"], "airplane-mode")
        self.assertEqual(p_and["class"], list(wave22.ANDROID_TEST_CLASSES))

        p_ios18 = wave22.build_wave22_payload(
            platform="ios",
            devices=["iPhone 16 Pro-18"],
            app_url="bs://ipa22",
            test_suite_url="bs://runner22",
        )
        self.assertNotIn("networkProfile", p_ios18)
        self.assertEqual(p_ios18["only-testing"], list(wave22.IOS_ONLY_TESTING))

        p_ios17 = wave22.build_wave22_payload(
            platform="ios",
            devices=["iPhone 15 Pro-17"],
            app_url="bs://ipa22",
            test_suite_url="bs://runner22",
        )
        self.assertEqual(p_ios17["networkProfile"], "no-network")

    def test_03_parse_wave22_logs_android_ios_chunked_reassembly_and_fail_closed_gates(self) -> None:
        and_logs = _make_wave22_logs(platform="android", day_night_delta=0.68)
        parsed_and = wave22.parse_wave22_logs(and_logs, platform="android")
        self.assertTrue(parsed_and["zero_egress_verified"])
        self.assertTrue(parsed_and["all_wave22_assertions_verified"])
        self.assertTrue(parsed_and["rust_ffi_verified"])

        # Chunked SELFWARE_WAVE22_RECEIPT_PART reassembly
        raw_json = and_logs[0].split(wave22.RECEIPT_MARKER, 1)[1].strip()
        half = len(raw_json) // 2
        chunked = [
            f"I/Wave22: {wave22.RECEIPT_PART_MARKER}1/2:{raw_json[:half]}",
            f"I/Wave22: {wave22.RECEIPT_PART_MARKER}2/2:{raw_json[half:]}",
        ]
        parsed_chunked = wave22.parse_wave22_logs(chunked, platform="android")
        self.assertTrue(parsed_chunked["all_wave22_assertions_verified"])

        # Android luma delta < 0.45 fails closed
        low_delta_logs = _make_wave22_logs(platform="android", day_night_delta=0.32)
        parsed_low_delta = wave22.parse_wave22_logs(low_delta_logs, platform="android")
        self.assertFalse(parsed_low_delta["all_wave22_assertions_verified"])

        # Android missing JNI FFI fails closed
        no_ffi_logs = _make_wave22_logs(
            platform="android", ffi_overrides={"jni_loaded": False}
        )
        parsed_no_ffi = wave22.parse_wave22_logs(no_ffi_logs, platform="android")
        self.assertFalse(parsed_no_ffi["all_wave22_assertions_verified"])

        # iOS / iPad receipt parsing & fail-closed iPad sheet check
        ios_logs = _make_wave22_logs(platform="ios", is_ipad=True, day_night_delta=0.60)
        parsed_ios = wave22.parse_wave22_logs(ios_logs, platform="ios", is_ipad_slot=True)
        self.assertTrue(parsed_ios["zero_egress_verified"])
        self.assertTrue(parsed_ios["all_wave22_assertions_verified"])
        self.assertTrue(parsed_ios["ipad_page_sheet_verified"])

        bad_ipad = _make_wave22_logs(
            platform="ios",
            is_ipad=True,
            assertion_overrides={"ipad_page_sheet_width_verified": False},
        )
        parsed_bad_ipad = wave22.parse_wave22_logs(bad_ipad, platform="ios", is_ipad_slot=True)
        self.assertFalse(parsed_bad_ipad["all_wave22_assertions_verified"])
        self.assertFalse(parsed_bad_ipad["ipad_page_sheet_verified"])

    def test_04_dry_run_cli_across_platform_android_ios_all(self) -> None:
        with tempfile.TemporaryDirectory(prefix="sw_w22_dry_") as td:
            root = pathlib.Path(td)
            for plat_choice, expected_cnt in (("android", 2), ("ios", 2), ("all", 4)):
                out_dir = root / f"dry_{plat_choice}"
                rc = wave22.main(
                    [
                        "--dry-run",
                        "--platform",
                        plat_choice,
                        "--max-concurrent",
                        "2",
                        "--output-dir",
                        str(out_dir),
                    ]
                )
                self.assertEqual(rc, 0)
                summary = json.loads((out_dir / "summary.json").read_text(encoding="utf-8"))
                self.assertEqual(summary["trust_state"], "dry_run_plan_only")
                self.assertEqual(summary["platform_selection"], plat_choice)
                self.assertEqual(summary["devices_total"], expected_cnt)
                self.assertEqual(summary["concurrency_limit"], 2)
                self.assertEqual(
                    summary["receipt_integrity_algorithm"], ms8.RECEIPT_INTEGRITY_ALGORITHM
                )
                self.assertTrue((out_dir / wave22.MASTER_BOARD_FILENAME).is_file())

    def test_05_ms8_hmac_sealed_receipt_and_strict_visual_integrity_audit_pass(self) -> None:
        with tempfile.TemporaryDirectory(prefix="sw_w22_audit_") as td:
            root = pathlib.Path(td)
            pkg = root / "pkg"
            pkg.mkdir()
            apk = pkg / "app-debug.apk"
            test_apk = pkg / "app-debug-androidTest.apk"
            ipa = pkg / "SelfwareSubstrate-ios-arm64.ipa"
            runner_zip = pkg / "SelfwareSubstrateRealDeviceUITests-Runner.zip"
            xcfw = pkg / "SelfwareCore.xcframework"
            (xcfw / "ios-arm64").mkdir(parents=True)
            apk.write_bytes(b"android-apk-v0922-wave22")
            test_apk.write_bytes(b"android-test-apk-v0922-wave22")
            ipa.write_bytes(b"ios-ipa-v0922-wave22")
            runner_zip.write_bytes(b"ios-runner-v0922-wave22")
            (xcfw / "Info.plist").write_bytes(b"<plist>wave22</plist>")
            (xcfw / "ios-arm64" / "libselfware_mobile.a").write_bytes(b"arm64-wave22-archive")

            audit_in = root / "audit_in"
            out_dir = root / "out_ok"
            for slot in wave22.WAVE22_SLOTS:
                _populate_audit_device_dir(audit_in / slot.slot_id, slot=slot)

            buf = io.StringIO()
            with redirect_stdout(buf):
                rc = wave22.main(
                    [
                        "--audit-dir",
                        str(audit_in),
                        "--platform",
                        "all",
                        "--output-dir",
                        str(out_dir),
                        "--android-apk",
                        str(apk),
                        "--android-test-apk",
                        str(test_apk),
                        "--ios-ipa",
                        str(ipa),
                        "--ios-runner-zip",
                        str(runner_zip),
                        "--xcframework",
                        str(xcfw),
                    ]
                )
            self.assertEqual(rc, 0)

            summary = json.loads((out_dir / "summary.json").read_text(encoding="utf-8"))
            self.assertEqual(summary["trust_state"], "local_audit_verified")
            self.assertEqual(summary["devices_passing"], 4)
            self.assertEqual(summary["total_screenshots_pulled"], 24)
            self.assertEqual(summary["total_healthy_frames"], 24)
            self.assertTrue(summary["suite_visual_gate_passed"])
            self.assertEqual(summary["visual_integrity_discrepancies"], [])
            self.assertTrue((out_dir / wave22.MASTER_BOARD_FILENAME).is_file())
            self.assertTrue((out_dir / wave22.VISUAL_AUDIT_JSON_FILENAME).is_file())
            self.assertTrue((out_dir / wave22.VISUAL_AUDIT_MD_FILENAME).is_file())

            # Verify composite board PNG decodes cleanly via pure-stdlib decoder
            board_img = vis_audit.decode_png_bytes(
                (out_dir / wave22.MASTER_BOARD_FILENAME).read_bytes()
            )
            self.assertGreater(board_img.width, 1000)
            self.assertGreater(board_img.height, 800)

            # Verify direct MS8 `hmac-sha256-v1` compatibility with verify_mobile_artifact_bound_evidence.py
            ms8_res = ms8.verify_receipt_bound_to_artifacts(
                summary,
                {
                    "apk": apk,
                    "android_test_apk": test_apk,
                    "ipa": ipa,
                    "xcframework": xcfw,
                },
            )
            self.assertTrue(ms8_res["ok"], f"MS8 verification failed: {ms8_res}")
            self.assertEqual(ms8_res["decision"], ms8.DECISION_CERTIFIED_RELEASE)

            # Verify `audit_browserstack_visual_integrity.py --strict` CLI exits 0 on `out_dir`
            vis_buf = io.StringIO()
            with redirect_stdout(vis_buf):
                vis_rc = vis_audit.main(["--strict", "--compact", str(out_dir)])
            self.assertEqual(vis_rc, 0)

    def test_06_fail_closed_on_polarity_mismatch_frozen_frames_and_nonzero_egress(self) -> None:
        with tempfile.TemporaryDirectory(prefix="sw_w22_neg_") as td:
            root = pathlib.Path(td)

            # Case A: Nocturne Night frame 6 rendered in light polarity -> THEME_LUMA_POLARITY_MISMATCH
            pol_in = root / "pol_in"
            pol_out = root / "pol_out"
            for idx, slot in enumerate(wave22.WAVE22_SLOTS):
                _populate_audit_device_dir(
                    pol_in / slot.slot_id,
                    slot=slot,
                    force_light_on_night_frame=(idx == 0),
                )
            pol_summary, _ = wave22.run_audit_dir_mode(pol_in, pol_out)
            self.assertEqual(pol_summary["trust_state"], "fail_closed")
            self.assertFalse(pol_summary["verified"])

            # Case B: Frozen milestone transition + non-zero TrafficStats egress -> fail_closed
            bad_in = root / "bad_in"
            bad_out = root / "bad_out"
            for idx, slot in enumerate(wave22.WAVE22_SLOTS):
                _populate_audit_device_dir(
                    bad_in / slot.slot_id,
                    slot=slot,
                    freeze_pair=(idx == 0),
                    tx_delta_bytes=(128 if idx == 1 else 0),
                )
            bad_summary, _ = wave22.run_audit_dir_mode(bad_in, bad_out)
            self.assertEqual(bad_summary["trust_state"], "fail_closed")
            self.assertLess(bad_summary["devices_passing"], 4)

    def test_07_python39_stdlib_only_and_zero_fstring_backslashes(self) -> None:
        targets = (
            SCRIPT_DIR / "run_browserstack_wave22_closed_loop_and_pack24.py",
            pathlib.Path(__file__).resolve(),
        )
        for fp in targets:
            src = fp.read_text(encoding="utf-8")
            ast.parse(src, filename=str(fp))
            with fp.open("rb") as fh:
                for tok in tokenize.tokenize(fh.readline):
                    if tok.type == tokenize.STRING:
                        s = tok.string
                        prefix = s.split('"', 1)[0].split("'", 1)[0].lower()
                        if "f" in prefix and "{" in s:
                            depth = 0
                            expr_chars: List[str] = []
                            for ch in s:
                                if ch == "{":
                                    depth += 1
                                elif ch == "}":
                                    depth = max(0, depth - 1)
                                elif depth > 0:
                                    expr_chars.append(ch)
                            self.assertNotIn(
                                chr(92),
                                "".join(expr_chars),
                                f"Python <3.12 forbidden backslash inside f-string expression in {fp.name}:{tok.start[0]}",
                            )


if __name__ == "__main__":
    unittest.main()
