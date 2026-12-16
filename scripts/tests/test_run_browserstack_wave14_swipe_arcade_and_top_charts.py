#!/usr/bin/env python3
"""Hermetic `--without-pip` bare-venv unit tests for
`scripts/run_browserstack_wave14_swipe_arcade_and_top_charts.py` (`>= 12` tests).
"""
from __future__ import annotations

import ast
import json
import pathlib
import sys
import tempfile
import tokenize
import unittest
from typing import Any, Dict, List

SCRIPT_DIR = pathlib.Path(__file__).resolve().parent.parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

import run_browserstack_wave9_visual_craft as wave9  # noqa: E402
import run_browserstack_wave14_swipe_arcade_and_top_charts as wave14  # noqa: E402


def _make_full_passing_wave14_logs() -> List[str]:
    r1: Dict[str, Any] = {
        "suite": "wave14_swipe_arcade_android",
        "testcase_name": "test01SwipeArcadeStudioFiveFramesZeroEgress",
        "platform": "android",
        "tablet_two_column_folio_spread_detected": True,
        "touch_target_violations_count": 0,
        "clipped_elements_count": 0,
        "ambient_egress_bytes": 0,
        "cloud_egress_bytes": 0,
        "zero_egress_verified": True,
        "violations": [],
        "assertions": {
            "fox_lane_dodge_day_and_night_verified": True,
            "vellum_2048_press_verified": True,
            "inbox_zero_qwen35_draft_verified": True,
            "swipe_arcade_8app_catalog_verified": True,
        },
        "milestones": [
            {"name": name, "elapsed_sec": float(idx * 2), "mean_luminance": 0.72, "std_luminance": 0.18}
            for idx, name in enumerate(wave14.EXPECTED_WAVE14_MILESTONES[:5], 1)
        ],
    }
    r2: Dict[str, Any] = {
        "suite": "wave14_top_charts_android",
        "testcase_name": "test02TopChartsWidgetsStudioFourFramesZeroEgress",
        "platform": "android",
        "tablet_two_column_folio_spread_detected": True,
        "touch_target_violations_count": 0,
        "clipped_elements_count": 0,
        "ambient_egress_bytes": 0,
        "cloud_egress_bytes": 0,
        "zero_egress_verified": True,
        "violations": [],
        "assertions": {
            "top_charts_widgy_mononote_streaks_shortcuts_verified": True,
            "top_charts_things3_magic_plus_and_fantastical_verified": True,
            "top_charts_onesec_and_camscanner_pq_pdf_night_verified": True,
            "top_charts_16app_leaders_matrix_verified": True,
        },
        "milestones": [
            {"name": name, "elapsed_sec": float(idx * 2), "mean_luminance": 0.68, "std_luminance": 0.17}
            for idx, name in enumerate(wave14.EXPECTED_WAVE14_MILESTONES[5:9], 1)
        ],
    }
    r3: Dict[str, Any] = {
        "suite": "wave14_enablement_6model_mix_android",
        "testcase_name": "test03EndpointEnablementSixModelMixAndLoraSoupZeroEgress",
        "platform": "android",
        "tablet_two_column_folio_spread_detected": True,
        "touch_target_violations_count": 0,
        "clipped_elements_count": 0,
        "ambient_egress_bytes": 0,
        "cloud_egress_bytes": 0,
        "zero_egress_verified": True,
        "violations": [],
        "assertions": {
            "enablement_local_6model_mix_and_16lora_soup_verified": True,
        },
        "milestones": [
            {
                "name": wave14.EXPECTED_WAVE14_MILESTONES[9],
                "elapsed_sec": 3.5,
                "mean_luminance": 0.19,
                "std_luminance": 0.16,
            }
        ],
    }
    return [
        "I/Wave14: TrafficStats UID TX delta=0 B (test01)\n"
        + f"{wave14.RECEIPT_MARKER}{json.dumps(r1)}\n",
        "I/Wave14: TrafficStats UID TX delta=0 B (test02)\n"
        + f"{wave14.RECEIPT_MARKER}{json.dumps(r2)}\n",
        "I/Wave14: TrafficStats UID TX delta=0 B (test03)\n"
        + f"{wave14.RECEIPT_MARKER}{json.dumps(r3)}\n",
    ]


class Wave14SwipeArcadeAndTopChartsRunnerTests(unittest.TestCase):
    def test_01_six_diverse_slots_three_android_three_ios_and_tablets(self) -> None:
        self.assertEqual(len(wave14.WAVE14_SLOTS), 6)
        android_slots = [s for s in wave14.WAVE14_SLOTS if s.platform == "android"]
        ios_slots = [s for s in wave14.WAVE14_SLOTS if s.platform == "ios"]
        self.assertEqual(len(android_slots), 3)
        self.assertEqual(len(ios_slots), 3)
        self.assertEqual(sum(1 for s in android_slots if s.form_factor == "tablet"), 1)
        self.assertEqual(sum(1 for s in ios_slots if s.form_factor == "tablet"), 1)
        preferred = {s.preferred for s in wave14.WAVE14_SLOTS}
        self.assertIn("Google Pixel 9 Pro-15.0", preferred)
        self.assertIn("Samsung Galaxy S24 Ultra-14.0", preferred)
        self.assertIn("Samsung Galaxy Tab A9 Plus-14.0", preferred)
        self.assertIn("iPhone 16 Pro-18", preferred)
        self.assertIn("iPhone 16e-18", preferred)
        self.assertIn("iPad Air 13 2025-18", preferred)

    def test_02_ten_canonical_milestone_names_and_nine_assertions(self) -> None:
        self.assertEqual(len(wave14.EXPECTED_WAVE14_MILESTONES), 10)
        self.assertEqual(len(set(wave14.EXPECTED_WAVE14_MILESTONES)), 10)
        self.assertEqual(
            wave14.EXPECTED_WAVE14_MILESTONES[0], "01_fox_lane_dodge_day_gameplay"
        )
        self.assertEqual(
            wave14.EXPECTED_WAVE14_MILESTONES[5],
            "06_top_charts_widgy_mononote_streaks_day",
        )
        self.assertEqual(
            wave14.EXPECTED_WAVE14_MILESTONES[9],
            "10_enablement_local_6model_mix_and_lora_soup_verified",
        )
        self.assertEqual(len(wave14.REQUIRED_WAVE14_ASSERTIONS), 9)

    def test_03_clamp_batch_size_strictly_capped_at_two(self) -> None:
        self.assertEqual(wave14.MAX_CONCURRENT_SESSIONS, 2)
        self.assertEqual(wave14.clamp_batch_size(0), 1)
        self.assertEqual(wave14.clamp_batch_size(-3), 1)
        self.assertEqual(wave14.clamp_batch_size(1), 1)
        self.assertEqual(wave14.clamp_batch_size(2), 2)
        self.assertEqual(wave14.clamp_batch_size(5), 2)

    def test_04_plan_batches_isolates_ipads_from_iphones_and_caps_at_two(self) -> None:
        resolved = wave14.resolve_wave14_slots(wave14.WAVE14_SLOTS, None, allow_unverified=True)
        and_batches = wave14.plan_wave14_batches(resolved, "android", batch_size=5)
        ios_batches = wave14.plan_wave14_batches(resolved, "ios", batch_size=5)
        self.assertEqual([len(b) for b in and_batches], [2, 1])
        self.assertEqual([len(b) for b in ios_batches], [2, 1])
        self.assertTrue(
            all("ipad" not in str(s["resolved_device"]).lower() for s in ios_batches[0])
        )
        self.assertTrue(
            all("ipad" in str(s["resolved_device"]).lower() for s in ios_batches[1])
        )

    def test_05_android_payload_structure_and_airplane_mode(self) -> None:
        p = wave14.build_wave14_payload(
            platform="android",
            devices=[
                "Google Pixel 9 Pro-15.0",
                "Samsung Galaxy S24 Ultra-14.0",
                "Samsung Galaxy Tab A9 Plus-14.0",
            ],
            app_url="bs://app123",
            test_suite_url="bs://suite123",
            batch_index=1,
        )
        self.assertEqual(len(p["devices"]), 2)
        self.assertEqual(p["networkProfile"], "airplane-mode")
        self.assertEqual(p["class"], list(wave14.ANDROID_TEST_CLASSES))
        self.assertEqual(
            p["instrumentationParameters"]["SELFWARE_REQUIRE_ZERO_EGRESS"], "1"
        )
        self.assertFalse(p["networkLogs"])
        self.assertTrue(p["video"])

    def test_06_ios_iphone_vs_ipad_payload_network_profile_handling(self) -> None:
        p_phone = wave14.build_wave14_payload(
            platform="ios",
            devices=["iPhone 16 Pro-18", "iPhone 16e-18"],
            app_url="bs://ipa123",
            test_suite_url="bs://runner123",
        )
        self.assertEqual(p_phone["networkProfile"], "no-network")
        self.assertEqual(p_phone["only-testing"], list(wave14.IOS_ONLY_TESTING))
        self.assertNotIn("SELFWARE_SIM_SHEET", p_phone["environmentVariables"])

        p_ipad = wave14.build_wave14_payload(
            platform="ios",
            devices=["iPad Air 13 2025-18"],
            app_url="bs://ipa123",
            test_suite_url="bs://runner123",
        )
        self.assertNotIn("networkProfile", p_ipad)

    def test_07_match_receipt_to_testcase_by_explicit_name_over_index(self) -> None:
        # Simulate JUnit executing testcases out of order vs receipts
        tcs = [
            {"name": "test03EndpointEnablementSixModelMixAndLoraSoupZeroEgress", "video": "v#t=60,80"},
            {"name": "test01SwipeArcadeStudioFiveFramesZeroEgress", "video": "v#t=5,35"},
            {"name": "test02TopChartsWidgetsStudioFourFramesZeroEgress", "video": "v#t=35,60"},
        ]
        rec1 = {"testcase_name": "test01SwipeArcadeStudioFiveFramesZeroEgress"}
        matched = wave14.match_receipt_to_testcase(rec1, 0, tcs)
        self.assertIsNotNone(matched)
        assert matched is not None
        self.assertEqual(matched["video"], "v#t=5,35")

    def test_08_parse_wave14_logs_full_ten_milestones_and_zero_egress_pass(self) -> None:
        parsed = wave14.parse_wave14_logs(_make_full_passing_wave14_logs())
        self.assertEqual(parsed["receipts_count"], 3)
        self.assertTrue(parsed["zero_egress_verified"])
        self.assertTrue(parsed["all_wave14_assertions_verified"])
        self.assertTrue(parsed["all_10_milestones_logged"])
        self.assertTrue(parsed["tablet_two_column_folio_spread_detected"])
        self.assertEqual(parsed["ambient_egress_bytes"], 0)
        self.assertEqual(parsed["violations"], [])

    def test_09_parse_wave14_logs_fails_closed_on_nonzero_trafficstats_tx(self) -> None:
        logs = _make_full_passing_wave14_logs()
        logs.append("I/Wave14: TrafficStats UID TX delta=128 B (unexpected)\n")
        parsed = wave14.parse_wave14_logs(logs)
        self.assertFalse(parsed["zero_egress_verified"])
        self.assertEqual(parsed["ambient_egress_bytes"], 128)
        self.assertTrue(any("TrafficStats" in v for v in parsed["violations"]))

    def test_10_parse_wave14_logs_fails_closed_on_nonzero_receipt_cloud_egress(self) -> None:
        logs = _make_full_passing_wave14_logs()
        logs[0] = logs[0].replace('"cloud_egress_bytes": 0', '"cloud_egress_bytes": 42')
        parsed = wave14.parse_wave14_logs(logs)
        self.assertFalse(parsed["zero_egress_verified"])
        self.assertTrue(any("cloud_egress_bytes=42" in v for v in parsed["violations"]))

    def test_11_parse_wave14_logs_fails_closed_on_missing_milestone_or_touch_violation(self) -> None:
        logs = _make_full_passing_wave14_logs()
        # Drop the 3rd receipt (missing milestone 10 + missing enablement flag) and add touch violation
        tampered = [
            logs[0].replace(
                '"touch_target_violations_count": 0',
                '"touch_target_violations_count": 2',
            ),
            logs[1],
        ]
        parsed = wave14.parse_wave14_logs(tampered)
        self.assertFalse(parsed["zero_egress_verified"])
        self.assertFalse(parsed["all_wave14_assertions_verified"])
        self.assertFalse(parsed["all_10_milestones_logged"])
        self.assertTrue(
            any("missing_milestone:10_enablement" in v for v in parsed["violations"])
        )
        self.assertTrue(
            any("touch_target_violations_count=2" in v for v in parsed["violations"])
        )

    def test_12_render_wave14_master_board_pure_stdlib_png_valid(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            td_p = pathlib.Path(td)
            shots: List[str] = []
            rgb = bytes([244, 239, 228] * (24 * 36))
            sample_png = wave9.encode_png_rgb(24, 36, rgb)
            for ms_name in wave14.EXPECTED_WAVE14_MILESTONES:
                fp = td_p / f"{ms_name}.png"
                fp.write_bytes(sample_png)
                shots.append(str(fp))

            records = [
                {
                    "slot_id": "android_pixel9_pro_flagship",
                    "platform": "android",
                    "form_factor": "phone",
                    "device_key": "Google Pixel 9 Pro-15.0",
                    "session_status": "passed",
                    "zero_egress_verified": True,
                    "tablet_two_column_folio_spread_detected": False,
                    "screenshot_paths": shots,
                }
            ]
            board_path = td_p / "wave14_real_device_master_board.png"
            meta = wave14.render_wave14_master_board(records, board_path, mode="live")
            self.assertTrue(board_path.is_file())
            self.assertGreater(meta["width"], 1800)
            self.assertGreater(meta["height"], 400)
            self.assertGreater(meta["size_bytes"], 4096)

    def test_13_dry_run_writes_summary_report_and_master_board(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            out_dir = pathlib.Path(td)
            rc = wave14.main(["--dry-run", "--output-dir", str(out_dir)])
            self.assertEqual(rc, 0)
            summary = json.loads((out_dir / "summary.json").read_text(encoding="utf-8"))
            self.assertEqual(summary["schema_version"], wave14.SCHEMA_VERSION)
            self.assertEqual(summary["trust_state"], "dry_run_plan_only")
            self.assertEqual(summary["devices_total"], 6)
            self.assertIn("all_devices_zero_egress_verified", summary)
            self.assertIn("devices_zero_egress_verified", summary)
            self.assertTrue((out_dir / "report.md").is_file())
            self.assertTrue((out_dir / "wave14_real_device_master_board.png").is_file())

    def test_14_source_hygiene_zero_fstring_backslashes_and_stdlib_safe(self) -> None:
        runner_path = SCRIPT_DIR / "run_browserstack_wave14_swipe_arcade_and_top_charts.py"
        src = runner_path.read_text(encoding="utf-8")
        tree = ast.parse(src, filename=str(runner_path))
        self.assertIsNotNone(tree)

        # Ensure zero backslashes appear inside any f-string token (Python 3.9-3.11 safe)
        with runner_path.open("rb") as fh:
            for tok in tokenize.tokenize(fh.readline):
                if tok.type == tokenize.STRING:
                    prefix = tok.string.split('"', 1)[0].split("'", 1)[0].lower()
                    if "f" in prefix:
                        self.assertNotIn(
                            "\\",
                            tok.string,
                            f"Forbidden backslash inside f-string at line {tok.start[0]}: {tok.string}",
                        )


    def test_15_exclude_devices_resolves_slot_to_documented_fallback(self) -> None:
        fake_catalog = wave9.parse_devices_catalog(
            [
                {"device": "iPhone 16 Pro", "os": "ios", "os_version": "18"},
                {"device": "iPhone 16", "os": "ios", "os_version": "18"},
            ]
        )
        filtered = [
            d
            for d in fake_catalog
            if wave9.normalize_device_key(d.device_key)
            != wave9.normalize_device_key("iPhone 16 Pro-18")
        ]
        slot = [
            s
            for s in wave14.WAVE14_SLOTS
            if s.slot_id == "ios_iphone16_pro_dynamic_island"
        ]
        resolved = wave14.resolve_wave14_slots(slot, filtered, allow_unverified=False)
        self.assertEqual(len(resolved), 1)
        self.assertEqual(resolved[0]["resolved_device"], "iPhone 16-18")


if __name__ == "__main__":
    unittest.main()
