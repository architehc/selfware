#!/usr/bin/env python3
"""Hermetic `--without-pip` bare-venv unit tests for
`scripts/run_browserstack_wave16_sovereign_lan_mesh.py` (`>= 16` tests).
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
import run_browserstack_wave16_sovereign_lan_mesh as wave16  # noqa: E402


def _make_full_passing_wave16_logs(*, tablet_spread: bool = True) -> List[str]:
    lum_profile = (0.85, 0.82, 0.13, 0.14, 0.84, 0.11)
    receipt: Dict[str, Any] = {
        "suite": "wave16_sovereign_lan_mesh_android",
        "testcase_name": "test01Wave16SovereignLanMeshSixFramesZeroEgress",
        "wave": "wave16_sovereign_lan_mesh",
        "platform": "android",
        "tablet_two_column_folio_spread_detected": tablet_spread,
        "touch_target_violations_count": 0,
        "clipped_elements_count": 0,
        "ambient_egress_bytes": 0,
        "cloud_egress_bytes": 0,
        "zero_egress_verified": True,
        "violations": [],
        "assertions": {
            "mesh_pq_sas_pairing_day_verified": True,
            "mesh_public_wan_blocked_day_verified": True,
            "mesh_airlock_drop_quarantine_night_verified": True,
            "mesh_duo_folio_crdt_board_night_verified": True,
            "mesh_silicon_booster_42ms_fallback_day_verified": True,
            "mesh_airgap_zero_egress_ledger_verified": True,
        },
        "milestones": [
            {
                "name": name,
                "elapsed_sec": float(idx * 3),
                "mean_luminance": lum_profile[idx - 1],
                "std_luminance": 0.18,
            }
            for idx, name in enumerate(wave16.EXPECTED_WAVE16_MILESTONES, 1)
        ],
    }
    return [
        "I/Wave16SovereignLanMesh: TrafficStats UID TX delta=0 B (test01)\n"
        + f"{wave16.RECEIPT_MARKER}{json.dumps(receipt)}\n"
    ]


class Wave16SovereignLanMeshRunnerTests(unittest.TestCase):
    def test_01_four_diverse_physical_slots_two_android_two_ios_and_tablets(self) -> None:
        self.assertEqual(len(wave16.WAVE16_SLOTS), 4)
        android_slots = [s for s in wave16.WAVE16_SLOTS if s.platform == "android"]
        ios_slots = [s for s in wave16.WAVE16_SLOTS if s.platform == "ios"]
        self.assertEqual(len(android_slots), 2)
        self.assertEqual(len(ios_slots), 2)
        self.assertEqual(sum(1 for s in android_slots if s.form_factor == "tablet"), 1)
        self.assertEqual(sum(1 for s in ios_slots if s.form_factor == "tablet"), 1)
        preferred = {s.preferred for s in wave16.WAVE16_SLOTS}
        self.assertEqual(
            preferred,
            {
                "Google Pixel 9 Pro-15.0",
                "Samsung Galaxy Tab A9 Plus-14.0",
                "iPhone 16 Pro-18",
                "iPad Air 13 2025-18",
            },
        )

    def test_02_six_canonical_milestone_names_and_six_required_assertions(self) -> None:
        self.assertEqual(len(wave16.EXPECTED_WAVE16_MILESTONES), 6)
        self.assertEqual(len(set(wave16.EXPECTED_WAVE16_MILESTONES)), 6)
        self.assertEqual(
            wave16.EXPECTED_WAVE16_MILESTONES,
            (
                "01_mesh_pq_sas_pairing_day",
                "02_mesh_public_wan_blocked_day",
                "03_mesh_airlock_drop_quarantine_night",
                "04_mesh_duo_folio_crdt_board_night",
                "05_mesh_silicon_booster_42ms_fallback_day",
                "06_mesh_airgap_zero_egress_ledger_verified",
            ),
        )
        self.assertEqual(len(wave16.REQUIRED_WAVE16_ASSERTIONS), 6)
        self.assertEqual(
            wave16.MASTER_BOARD_FILENAME,
            "wave16_lan_mesh_real_device_board.png",
        )

    def test_03_clamp_batch_size_strictly_capped_at_two(self) -> None:
        self.assertEqual(wave16.MAX_CONCURRENT_SESSIONS, 2)
        self.assertEqual(wave16.clamp_batch_size(0), 1)
        self.assertEqual(wave16.clamp_batch_size(-4), 1)
        self.assertEqual(wave16.clamp_batch_size(1), 1)
        self.assertEqual(wave16.clamp_batch_size(2), 2)
        self.assertEqual(wave16.clamp_batch_size(8), 2)

    def test_04_plan_batches_isolates_ipad_from_iphone_and_pairs_android(self) -> None:
        resolved = wave16.resolve_wave16_slots(
            wave16.WAVE16_SLOTS, None, allow_unverified=True
        )
        and_batches = wave16.plan_wave16_batches(resolved, "android", batch_size=5)
        ios_batches = wave16.plan_wave16_batches(resolved, "ios", batch_size=5)
        self.assertEqual([len(b) for b in and_batches], [2])
        self.assertEqual([len(b) for b in ios_batches], [1, 1])
        self.assertTrue(
            all("ipad" not in str(s["resolved_device"]).lower() for s in ios_batches[0])
        )
        self.assertTrue(
            all("ipad" in str(s["resolved_device"]).lower() for s in ios_batches[1])
        )

    def test_05_android_payload_structure_and_airplane_mode(self) -> None:
        p = wave16.build_wave16_payload(
            platform="android",
            devices=[
                "Google Pixel 9 Pro-15.0",
                "Samsung Galaxy Tab A9 Plus-14.0",
                "Samsung Galaxy S24 Ultra-14.0",
            ],
            app_url="bs://app16",
            test_suite_url="bs://suite16",
            batch_index=1,
        )
        self.assertEqual(len(p["devices"]), 2)
        self.assertEqual(p["networkProfile"], "airplane-mode")
        self.assertEqual(p["class"], list(wave16.ANDROID_TEST_CLASSES))
        self.assertEqual(
            p["instrumentationParameters"]["SELFWARE_REQUIRE_ZERO_EGRESS"], "1"
        )
        self.assertEqual(
            p["instrumentationParameters"]["SELFWARE_QA_PROFILE"],
            "wave16_sovereign_lan_mesh",
        )
        self.assertFalse(p["networkLogs"])
        self.assertTrue(p["video"])

    def test_06_ios_iphone_vs_ipad_payload_network_profile_handling(self) -> None:
        p_phone = wave16.build_wave16_payload(
            platform="ios",
            devices=["iPhone 16 Pro-18"],
            app_url="bs://ipa16",
            test_suite_url="bs://runner16",
        )
        self.assertEqual(p_phone["networkProfile"], "no-network")
        self.assertEqual(p_phone["only-testing"], list(wave16.IOS_ONLY_TESTING))
        self.assertNotIn("SELFWARE_SIM_SHEET", p_phone["environmentVariables"])

        p_ipad = wave16.build_wave16_payload(
            platform="ios",
            devices=["iPad Air 13 2025-18"],
            app_url="bs://ipa16",
            test_suite_url="bs://runner16",
        )
        self.assertNotIn("networkProfile", p_ipad)

    def test_07_parse_args_supports_live_flag_and_concurrency_cap(self) -> None:
        args = wave16.parse_args(["--live", "--batch-size", "9"])
        self.assertTrue(args.live)
        self.assertEqual(wave16.clamp_batch_size(args.batch_size), 2)

    def test_08_match_receipt_to_testcase_by_explicit_name_over_index(self) -> None:
        tcs = [
            {"name": "otherHelperTest", "video": "v#t=0,5"},
            {
                "name": "test01Wave16SovereignLanMeshSixFramesZeroEgress",
                "video": "v#t=5,34",
            },
        ]
        rec = {"testcase_name": "test01Wave16SovereignLanMeshSixFramesZeroEgress"}
        matched = wave16.match_receipt_to_testcase(rec, 0, tcs)
        self.assertIsNotNone(matched)
        assert matched is not None
        self.assertEqual(matched["video"], "v#t=5,34")

    def test_09_parse_wave16_logs_full_six_milestones_and_zero_egress_pass(self) -> None:
        parsed = wave16.parse_wave16_logs(
            _make_full_passing_wave16_logs(tablet_spread=True),
            require_tablet_folio_spread=True,
        )
        self.assertEqual(parsed["receipts_count"], 1)
        self.assertTrue(parsed["zero_egress_verified"])
        self.assertTrue(parsed["all_wave16_assertions_verified"])
        self.assertTrue(parsed["all_6_milestones_logged"])
        self.assertTrue(parsed["tablet_two_column_folio_spread_detected"])
        self.assertEqual(parsed["ambient_egress_bytes"], 0)
        self.assertEqual(parsed["violations"], [])

    def test_10_parse_wave16_logs_fails_closed_on_nonzero_trafficstats_tx(self) -> None:
        logs = _make_full_passing_wave16_logs()
        logs.append("I/Wave16SovereignLanMesh: TrafficStats UID TX delta=64 B (unexpected)\n")
        parsed = wave16.parse_wave16_logs(logs)
        self.assertFalse(parsed["zero_egress_verified"])
        self.assertEqual(parsed["ambient_egress_bytes"], 64)
        self.assertTrue(any("TrafficStats" in v for v in parsed["violations"]))

    def test_11_parse_wave16_logs_fails_closed_on_nonzero_receipt_cloud_egress(self) -> None:
        logs = _make_full_passing_wave16_logs()
        logs[0] = logs[0].replace('"cloud_egress_bytes": 0', '"cloud_egress_bytes": 19')
        parsed = wave16.parse_wave16_logs(logs)
        self.assertFalse(parsed["zero_egress_verified"])
        self.assertTrue(any("cloud_egress_bytes=19" in v for v in parsed["violations"]))

    def test_12_parse_wave16_logs_fails_closed_on_missing_milestone_or_touch_violation(self) -> None:
        logs = _make_full_passing_wave16_logs()
        tampered = [
            logs[0]
            .replace(
                '"touch_target_violations_count": 0',
                '"touch_target_violations_count": 1',
            )
            .replace(
                "06_mesh_airgap_zero_egress_ledger_verified",
                "06_unexpected_other_milestone",
            )
        ]
        parsed = wave16.parse_wave16_logs(tampered)
        self.assertFalse(parsed["zero_egress_verified"])
        self.assertFalse(parsed["all_wave16_assertions_verified"])
        self.assertFalse(parsed["all_6_milestones_logged"])
        self.assertTrue(
            any(
                "missing_milestone:06_mesh_airgap_zero_egress_ledger_verified" in v
                for v in parsed["violations"]
            )
        )
        self.assertTrue(
            any("touch_target_violations_count=1" in v for v in parsed["violations"])
        )

    def test_13_parse_wave16_logs_fails_closed_when_tablet_lacks_two_column_folio_spread(self) -> None:
        logs = _make_full_passing_wave16_logs(tablet_spread=False)
        parsed = wave16.parse_wave16_logs(logs, require_tablet_folio_spread=True)
        self.assertFalse(parsed["zero_egress_verified"])
        self.assertFalse(parsed["all_wave16_assertions_verified"])
        self.assertIn("tablet_missing_two_column_folio_spread", parsed["violations"])

    def test_14_build_wave16_summary_verifies_four_devices_zero_egress_and_both_tablets_spread(self) -> None:
        records = [
            {
                "slot_id": s.slot_id,
                "platform": s.platform,
                "form_factor": s.form_factor,
                "device_key": s.preferred,
                "session_status": "passed",
                "zero_egress_verified": True,
                "tablet_two_column_folio_spread_detected": (s.form_factor == "tablet"),
                "named_wave16_frames_count": 6,
                "healthy_frames_count": 6,
                "screenshot_paths": [f"/tmp/{m}.png" for m in wave16.EXPECTED_WAVE16_MILESTONES],
            }
            for s in wave16.WAVE16_SLOTS
        ]
        summary = wave16.build_wave16_summary(
            mode="live",
            batch_size=2,
            resolved_slots=[],
            builds=[],
            records=records,
            catalog_source="live_api",
        )
        self.assertEqual(summary["trust_state"], "live_real_device_verified")
        self.assertEqual(summary["devices_total"], 4)
        self.assertEqual(summary["devices_passing"], 4)
        self.assertEqual(summary["devices_zero_egress_verified"], 4)
        self.assertTrue(summary["all_devices_zero_egress_verified"])
        self.assertEqual(summary["tablets_total"], 2)
        self.assertEqual(summary["tablets_two_column_folio_spread_verified"], 2)
        self.assertTrue(summary["all_tablets_two_column_folio_spread_verified"])
        self.assertEqual(summary["devices_all_6_frames_captured"], 4)
        self.assertEqual(summary["total_screenshots_pulled"], 24)

    def test_15_build_wave16_summary_downgrades_trust_when_tablet_spread_missing(self) -> None:
        records = [
            {
                "slot_id": s.slot_id,
                "platform": s.platform,
                "form_factor": s.form_factor,
                "device_key": s.preferred,
                "session_status": "passed",
                "zero_egress_verified": True,
                "tablet_two_column_folio_spread_detected": False,
                "named_wave16_frames_count": 6,
                "healthy_frames_count": 6,
                "screenshot_paths": [f"/tmp/{m}.png" for m in wave16.EXPECTED_WAVE16_MILESTONES],
            }
            for s in wave16.WAVE16_SLOTS
        ]
        summary = wave16.build_wave16_summary(
            mode="live",
            batch_size=2,
            resolved_slots=[],
            builds=[],
            records=records,
            catalog_source="live_api",
        )
        self.assertEqual(summary["trust_state"], "live_partial_or_failed")
        self.assertFalse(summary["all_tablets_two_column_folio_spread_verified"])

    def test_16_render_wave16_master_board_pure_stdlib_png_valid(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            td_p = pathlib.Path(td)
            shots: List[str] = []
            rgb = bytes([244, 239, 228] * (24 * 36))
            sample_png = wave9.encode_png_rgb(24, 36, rgb)
            for ms_name in wave16.EXPECTED_WAVE16_MILESTONES:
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
            board_path = td_p / wave16.MASTER_BOARD_FILENAME
            meta = wave16.render_wave16_master_board(records, board_path, mode="live")
            self.assertTrue(board_path.is_file())
            self.assertGreater(meta["width"], 1600)
            self.assertGreater(meta["height"], 500)
            self.assertGreater(meta["size_bytes"], 4096)

    def test_17_dry_run_writes_summary_report_and_wave16_board(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            out_dir = pathlib.Path(td)
            rc = wave16.main(["--dry-run", "--output-dir", str(out_dir)])
            self.assertEqual(rc, 0)
            summary = json.loads((out_dir / "summary.json").read_text(encoding="utf-8"))
            self.assertEqual(summary["schema_version"], wave16.SCHEMA_VERSION)
            self.assertEqual(summary["trust_state"], "dry_run_plan_only")
            self.assertEqual(summary["devices_total"], 4)
            self.assertIn("all_devices_zero_egress_verified", summary)
            self.assertIn("all_tablets_two_column_folio_spread_verified", summary)
            self.assertTrue((out_dir / "report.md").is_file())
            self.assertTrue((out_dir / "wave16_lan_mesh_real_device_board.png").is_file())

    def test_18_source_hygiene_zero_fstring_backslashes_zero_secrets_and_exclude_fallback(self) -> None:
        runner_path = SCRIPT_DIR / "run_browserstack_wave16_sovereign_lan_mesh.py"
        src = runner_path.read_text(encoding="utf-8")
        tree = ast.parse(src, filename=str(runner_path))
        self.assertIsNotNone(tree)
        self.assertNotIn("BROWSERSTACK_ACCESS_KEY=", src)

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

        fake_catalog = wave9.parse_devices_catalog(
            [
                {"device": "Google Pixel 9 Pro", "os": "android", "os_version": "15.0"},
                {"device": "Google Pixel 9", "os": "android", "os_version": "15.0"},
            ]
        )
        filtered = [
            d
            for d in fake_catalog
            if wave9.normalize_device_key(d.device_key)
            != wave9.normalize_device_key("Google Pixel 9 Pro-15.0")
        ]
        slot = [
            s
            for s in wave16.WAVE16_SLOTS
            if s.slot_id == "android_pixel9_pro_flagship"
        ]
        resolved = wave16.resolve_wave16_slots(slot, filtered, allow_unverified=False)
        self.assertEqual(len(resolved), 1)
        self.assertEqual(resolved[0]["resolved_device"], "Google Pixel 9-15.0")


if __name__ == "__main__":
    unittest.main()
