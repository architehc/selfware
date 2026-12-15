#!/usr/bin/env python3
"""Hermetic bare-venv unit tests for `scripts/run_browserstack_wave13_endpoint_enablement.py`."""
from __future__ import annotations

import json
import pathlib
import sys
import tempfile
import unittest

SCRIPT_DIR = pathlib.Path(__file__).resolve().parent.parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

import run_browserstack_wave13_endpoint_enablement as wave13  # noqa: E402


class Wave13EndpointEnablementRunnerTests(unittest.TestCase):
    def test_01_eight_diverse_slots_and_capped_concurrency(self) -> None:
        self.assertEqual(len(wave13.WAVE13_SLOTS), 8)
        self.assertEqual(sum(1 for s in wave13.WAVE13_SLOTS if s.platform == "android"), 4)
        self.assertEqual(sum(1 for s in wave13.WAVE13_SLOTS if s.platform == "ios"), 4)
        self.assertEqual(wave13.MAX_CONCURRENT_SESSIONS, 2)
        p_and = wave13.build_wave13_payload(
            platform="android",
            devices=["Samsung Galaxy S21-12.0", "Google Pixel 9 Pro-15.0", "Extra-14.0"],
            app_url="bs://app1",
            test_suite_url="bs://suite1",
        )
        self.assertEqual(len(p_and["devices"]), 2)
        self.assertEqual(p_and["networkProfile"], "airplane-mode")

    def test_02_ipad_omits_network_profile_automatically(self) -> None:
        p_ipad = wave13.build_wave13_payload(
            platform="ios",
            devices=["iPad Air 13 2025-18"],
            app_url="bs://ipa1",
            test_suite_url="bs://runner1",
        )
        self.assertNotIn("networkProfile", p_ipad)
        self.assertEqual(p_ipad["environmentVariables"]["SELFWARE_SIM_SHEET"], "endpoint_enablement")

    def test_03_parse_wave13_logs_and_fail_closed_on_egress(self) -> None:
        good_log = (
            "I/Wave13: TrafficStats UID TX delta=0 B\n"
            'SELFWARE_WAVE13_ENABLEMENT_RECEIPT:{"suite":"wave13","cloud_egress_bytes":0,'
            '"zero_egress_verified":true,"violations":[]}\n'
        )
        parsed = wave13.parse_wave13_logs([good_log])
        self.assertTrue(parsed["zero_egress_verified"])
        self.assertTrue(parsed["enablement_verified"])
        self.assertEqual(parsed["ambient_egress_bytes"], 0)

        bad_log = (
            "I/Wave13: TrafficStats UID TX delta=64 B\n"
            'SELFWARE_WAVE13_ENABLEMENT_RECEIPT:{"suite":"wave13","cloud_egress_bytes":0,'
            '"zero_egress_verified":true,"violations":[]}\n'
        )
        bad_parsed = wave13.parse_wave13_logs([bad_log])
        self.assertFalse(bad_parsed["zero_egress_verified"])
        self.assertTrue(len(bad_parsed["violations"]) >= 1)

    def test_04_dry_run_writes_clean_plan_summary(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            out = pathlib.Path(td)
            rc = wave13.main(["--dry-run", "--output-dir", str(out)])
            self.assertEqual(rc, 0)
            summary = json.loads((out / "summary.json").read_text(encoding="utf-8"))
            self.assertEqual(summary["trust_state"], "dry_run_plan_only")
            self.assertEqual(summary["devices_total"], 8)


if __name__ == "__main__":
    unittest.main()
