#!/usr/bin/env python3
"""Hermetic `--without-pip` bare-venv unit tests for
`scripts/run_browserstack_wave15_phi_policy_meta_agent.py` (`>= 12` tests).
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
import run_browserstack_wave15_phi_policy_meta_agent as wave15  # noqa: E402


def _make_full_passing_wave15_logs() -> List[str]:
    lum_profile = (0.83, 0.81, 0.11, 0.11, 0.83, 0.10)
    receipt: Dict[str, Any] = {
        "suite": "wave15_phi_policy_meta_agent_android",
        "testcase_name": "test01Wave15PhiPolicyMetaAgentSixFramesZeroEgress",
        "wave": "wave15_phi_policy_meta_agent",
        "platform": "android",
        "tablet_two_column_folio_spread_detected": True,
        "touch_target_violations_count": 0,
        "clipped_elements_count": 0,
        "ambient_egress_bytes": 0,
        "cloud_egress_bytes": 0,
        "zero_egress_verified": True,
        "violations": [],
        "assertions": {
            "phi_voc_tier_escalation_day_verified": True,
            "phi_simplex_taint_clamp_day_verified": True,
            "phi_18lora_subspace_router_night_verified": True,
            "phi_portfolio_splice_and_hibernate_night_verified": True,
            "phi_16kib_bandit_and_focus_lock_day_verified": True,
            "phi_airgap_zero_egress_ledger_verified": True,
        },
        "milestones": [
            {
                "name": name,
                "elapsed_sec": float(idx * 3),
                "mean_luminance": lum_profile[idx - 1],
                "std_luminance": 0.17,
            }
            for idx, name in enumerate(wave15.EXPECTED_WAVE15_MILESTONES, 1)
        ],
    }
    return [
        "I/Wave15PhiPolicyMetaAgent: TrafficStats UID TX delta=0 B (test01)\n"
        + f"{wave15.RECEIPT_MARKER}{json.dumps(receipt)}\n"
    ]


class Wave15PhiPolicyMetaAgentRunnerTests(unittest.TestCase):
    def test_01_four_diverse_physical_slots_two_android_two_ios_and_tablets(self) -> None:
        self.assertEqual(len(wave15.WAVE15_SLOTS), 4)
        android_slots = [s for s in wave15.WAVE15_SLOTS if s.platform == "android"]
        ios_slots = [s for s in wave15.WAVE15_SLOTS if s.platform == "ios"]
        self.assertEqual(len(android_slots), 2)
        self.assertEqual(len(ios_slots), 2)
        self.assertEqual(sum(1 for s in android_slots if s.form_factor == "tablet"), 1)
        self.assertEqual(sum(1 for s in ios_slots if s.form_factor == "tablet"), 1)
        preferred = {s.preferred for s in wave15.WAVE15_SLOTS}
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
        self.assertEqual(len(wave15.EXPECTED_WAVE15_MILESTONES), 6)
        self.assertEqual(len(set(wave15.EXPECTED_WAVE15_MILESTONES)), 6)
        self.assertEqual(
            wave15.EXPECTED_WAVE15_MILESTONES,
            (
                "01_phi_voc_tier_escalation_day",
                "02_phi_simplex_taint_clamp_day",
                "03_phi_18lora_subspace_router_night",
                "04_phi_portfolio_splice_and_hibernate_night",
                "05_phi_16kib_bandit_and_focus_lock_day",
                "06_phi_airgap_zero_egress_ledger_verified",
            ),
        )
        self.assertEqual(len(wave15.REQUIRED_WAVE15_ASSERTIONS), 6)
        self.assertEqual(
            wave15.MASTER_BOARD_FILENAME,
            "wave15_phi_meta_real_device_board.png",
        )

    def test_03_clamp_batch_size_strictly_capped_at_two(self) -> None:
        self.assertEqual(wave15.MAX_CONCURRENT_SESSIONS, 2)
        self.assertEqual(wave15.clamp_batch_size(0), 1)
        self.assertEqual(wave15.clamp_batch_size(-4), 1)
        self.assertEqual(wave15.clamp_batch_size(1), 1)
        self.assertEqual(wave15.clamp_batch_size(2), 2)
        self.assertEqual(wave15.clamp_batch_size(8), 2)

    def test_04_plan_batches_isolates_ipad_from_iphone_and_pairs_android(self) -> None:
        resolved = wave15.resolve_wave15_slots(
            wave15.WAVE15_SLOTS, None, allow_unverified=True
        )
        and_batches = wave15.plan_wave15_batches(resolved, "android", batch_size=5)
        ios_batches = wave15.plan_wave15_batches(resolved, "ios", batch_size=5)
        self.assertEqual([len(b) for b in and_batches], [2])
        self.assertEqual([len(b) for b in ios_batches], [1, 1])
        self.assertTrue(
            all("ipad" not in str(s["resolved_device"]).lower() for s in ios_batches[0])
        )
        self.assertTrue(
            all("ipad" in str(s["resolved_device"]).lower() for s in ios_batches[1])
        )

    def test_05_android_payload_structure_and_airplane_mode(self) -> None:
        p = wave15.build_wave15_payload(
            platform="android",
            devices=[
                "Google Pixel 9 Pro-15.0",
                "Samsung Galaxy Tab A9 Plus-14.0",
                "Samsung Galaxy S24 Ultra-14.0",
            ],
            app_url="bs://app15",
            test_suite_url="bs://suite15",
            batch_index=1,
        )
        self.assertEqual(len(p["devices"]), 2)
        self.assertEqual(p["networkProfile"], "airplane-mode")
        self.assertEqual(p["class"], list(wave15.ANDROID_TEST_CLASSES))
        self.assertEqual(
            p["instrumentationParameters"]["SELFWARE_REQUIRE_ZERO_EGRESS"], "1"
        )
        self.assertFalse(p["networkLogs"])
        self.assertTrue(p["video"])

    def test_06_ios_iphone_vs_ipad_payload_network_profile_handling(self) -> None:
        p_phone = wave15.build_wave15_payload(
            platform="ios",
            devices=["iPhone 16 Pro-18"],
            app_url="bs://ipa15",
            test_suite_url="bs://runner15",
        )
        self.assertEqual(p_phone["networkProfile"], "no-network")
        self.assertEqual(p_phone["only-testing"], list(wave15.IOS_ONLY_TESTING))
        self.assertNotIn("SELFWARE_SIM_SHEET", p_phone["environmentVariables"])

        p_ipad = wave15.build_wave15_payload(
            platform="ios",
            devices=["iPad Air 13 2025-18"],
            app_url="bs://ipa15",
            test_suite_url="bs://runner15",
        )
        self.assertNotIn("networkProfile", p_ipad)

    def test_07_match_receipt_to_testcase_by_explicit_name_over_index(self) -> None:
        tcs = [
            {"name": "otherHelperTest", "video": "v#t=0,5"},
            {
                "name": "test01Wave15PhiPolicyMetaAgentSixFramesZeroEgress",
                "video": "v#t=5,32",
            },
        ]
        rec = {"testcase_name": "test01Wave15PhiPolicyMetaAgentSixFramesZeroEgress"}
        matched = wave15.match_receipt_to_testcase(rec, 0, tcs)
        self.assertIsNotNone(matched)
        assert matched is not None
        self.assertEqual(matched["video"], "v#t=5,32")

    def test_08_parse_wave15_logs_full_six_milestones_and_zero_egress_pass(self) -> None:
        parsed = wave15.parse_wave15_logs(_make_full_passing_wave15_logs())
        self.assertEqual(parsed["receipts_count"], 1)
        self.assertTrue(parsed["zero_egress_verified"])
        self.assertTrue(parsed["all_wave15_assertions_verified"])
        self.assertTrue(parsed["all_6_milestones_logged"])
        self.assertTrue(parsed["tablet_two_column_folio_spread_detected"])
        self.assertEqual(parsed["ambient_egress_bytes"], 0)
        self.assertEqual(parsed["violations"], [])

    def test_09_parse_wave15_logs_fails_closed_on_nonzero_trafficstats_tx(self) -> None:
        logs = _make_full_passing_wave15_logs()
        logs.append("I/Wave15PhiPolicyMetaAgent: TrafficStats UID TX delta=64 B (unexpected)\n")
        parsed = wave15.parse_wave15_logs(logs)
        self.assertFalse(parsed["zero_egress_verified"])
        self.assertEqual(parsed["ambient_egress_bytes"], 64)
        self.assertTrue(any("TrafficStats" in v for v in parsed["violations"]))

    def test_10_parse_wave15_logs_fails_closed_on_nonzero_receipt_cloud_egress(self) -> None:
        logs = _make_full_passing_wave15_logs()
        logs[0] = logs[0].replace('"cloud_egress_bytes": 0', '"cloud_egress_bytes": 19')
        parsed = wave15.parse_wave15_logs(logs)
        self.assertFalse(parsed["zero_egress_verified"])
        self.assertTrue(any("cloud_egress_bytes=19" in v for v in parsed["violations"]))

    def test_11_parse_wave15_logs_fails_closed_on_missing_milestone_or_touch_violation(self) -> None:
        logs = _make_full_passing_wave15_logs()
        tampered = [
            logs[0]
            .replace(
                '"touch_target_violations_count": 0',
                '"touch_target_violations_count": 1',
            )
            .replace(
                "06_phi_airgap_zero_egress_ledger_verified",
                "06_unexpected_other_milestone",
            )
        ]
        parsed = wave15.parse_wave15_logs(tampered)
        self.assertFalse(parsed["zero_egress_verified"])
        self.assertFalse(parsed["all_wave15_assertions_verified"])
        self.assertFalse(parsed["all_6_milestones_logged"])
        self.assertTrue(
            any(
                "missing_milestone:06_phi_airgap_zero_egress_ledger_verified" in v
                for v in parsed["violations"]
            )
        )
        self.assertTrue(
            any("touch_target_violations_count=1" in v for v in parsed["violations"])
        )

    def test_12_build_wave15_summary_verifies_four_devices_zero_egress_accounting(self) -> None:
        records = [
            {
                "slot_id": s.slot_id,
                "platform": s.platform,
                "form_factor": s.form_factor,
                "device_key": s.preferred,
                "session_status": "passed",
                "zero_egress_verified": True,
                "named_wave15_frames_count": 6,
                "healthy_frames_count": 6,
                "screenshot_paths": [f"/tmp/{m}.png" for m in wave15.EXPECTED_WAVE15_MILESTONES],
            }
            for s in wave15.WAVE15_SLOTS
        ]
        summary = wave15.build_wave15_summary(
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
        self.assertEqual(summary["devices_all_6_frames_captured"], 4)
        self.assertEqual(summary["total_screenshots_pulled"], 24)

    def test_13_render_wave15_master_board_pure_stdlib_png_valid(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            td_p = pathlib.Path(td)
            shots: List[str] = []
            rgb = bytes([244, 239, 228] * (24 * 36))
            sample_png = wave9.encode_png_rgb(24, 36, rgb)
            for ms_name in wave15.EXPECTED_WAVE15_MILESTONES:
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
            board_path = td_p / wave15.MASTER_BOARD_FILENAME
            meta = wave15.render_wave15_master_board(records, board_path, mode="live")
            self.assertTrue(board_path.is_file())
            self.assertGreater(meta["width"], 1600)
            self.assertGreater(meta["height"], 500)
            self.assertGreater(meta["size_bytes"], 4096)

    def test_14_dry_run_writes_summary_report_and_wave15_board(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            out_dir = pathlib.Path(td)
            rc = wave15.main(["--dry-run", "--output-dir", str(out_dir)])
            self.assertEqual(rc, 0)
            summary = json.loads((out_dir / "summary.json").read_text(encoding="utf-8"))
            self.assertEqual(summary["schema_version"], wave15.SCHEMA_VERSION)
            self.assertEqual(summary["trust_state"], "dry_run_plan_only")
            self.assertEqual(summary["devices_total"], 4)
            self.assertIn("all_devices_zero_egress_verified", summary)
            self.assertIn("devices_zero_egress_verified", summary)
            self.assertTrue((out_dir / "report.md").is_file())
            self.assertTrue((out_dir / "wave15_phi_meta_real_device_board.png").is_file())

    def test_15_source_hygiene_zero_fstring_backslashes_and_stdlib_safe(self) -> None:
        runner_path = SCRIPT_DIR / "run_browserstack_wave15_phi_policy_meta_agent.py"
        src = runner_path.read_text(encoding="utf-8")
        tree = ast.parse(src, filename=str(runner_path))
        self.assertIsNotNone(tree)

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

    def test_16_exclude_devices_resolves_slot_to_documented_fallback(self) -> None:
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
            for s in wave15.WAVE15_SLOTS
            if s.slot_id == "ios_iphone16_pro_dynamic_island"
        ]
        resolved = wave15.resolve_wave15_slots(slot, filtered, allow_unverified=False)
        self.assertEqual(len(resolved), 1)
        self.assertEqual(resolved[0]["resolved_device"], "iPhone 16-18")


if __name__ == "__main__":
    unittest.main()
