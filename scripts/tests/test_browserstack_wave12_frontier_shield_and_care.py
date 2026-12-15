#!/usr/bin/env python3
"""Hermetic bare-venv unit tests for BrowserStack Wave 12 Frontier Shield & Care runner."""

from __future__ import annotations

import json
import pathlib
import sys
import tempfile
import unittest

SCRIPTS_DIR = pathlib.Path(__file__).resolve().parents[1]
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import run_browserstack_wave12_frontier_shield_and_care as w12  # noqa: E402


class BrowserStackWave12RunnerTests(unittest.TestCase):
    def test_01_batch_size_clamped_to_two(self) -> None:
        self.assertEqual(w12.clamp_batch_size(1), 1)
        self.assertEqual(w12.clamp_batch_size(2), 2)
        self.assertEqual(w12.clamp_batch_size(9), 2)
        self.assertEqual(w12.clamp_batch_size(0), 1)

    def test_02_target_slots_cover_non_nfc_tablets_and_phones_capped_batches(self) -> None:
        ids = [s.slot_id for s in w12.TARGET_DEVICE_SLOTS]
        self.assertEqual(
            ids,
            [
                "android_tablet_no_nfc_dg5",
                "android_flagship_48khz_dg7",
                "ios_compact_dg2",
                "ios_tablet_no_nfc_dg4",
            ],
        )
        resolved = w12.resolve_device_slots(w12.TARGET_DEVICE_SLOTS, None, allow_unverified=True)
        self.assertEqual(len(resolved), 4)
        self.assertEqual(resolved[0]["device_group"], "dg5_android_floor_tablet")
        self.assertEqual(resolved[3]["device_group"], "dg4_ios_pro_tablet_m5")
        android_batches = w12.plan_execution_batches(resolved, "android", batch_size=5)
        ios_batches = w12.plan_execution_batches(resolved, "ios", batch_size=5)
        self.assertEqual(len(android_batches), 1)
        self.assertLessEqual(len(android_batches[0]), 2)
        self.assertEqual(len(ios_batches), 1)
        self.assertLessEqual(len(ios_batches[0]), 2)

    def test_03_build_payload_android_and_ios_airplane_normalization(self) -> None:
        ap = w12.build_wave12_build_payload(
            platform="android",
            devices=[
                "Samsung Galaxy Tab A9 Plus-14.0",
                "Google Pixel 9 Pro-15.0",
                "Extra-14.0",
            ],
            network_profile="airplane-mode",
        )
        self.assertEqual(len(ap["devices"]), 2)
        self.assertEqual(ap["networkProfile"], "airplane-mode")
        self.assertEqual(
            ap["class"],
            ["design.selfware.substrate.Wave12FrontierShieldOutageAndCareInstrumentedTest"],
        )

        ip = w12.build_wave12_build_payload(
            platform="ios",
            devices=["iPhone 16e-18", "iPad Air 13 2025-18"],
            network_profile="airplane-mode",
        )
        self.assertEqual(ip["networkProfile"], "no-network")
        self.assertEqual(
            ip["only-testing"],
            [
                "SelfwareSubstrateRealDeviceUITests/"
                "Wave12FrontierShieldOutageAndCareRealDeviceUITests"
            ],
        )
        self.assertEqual(
            ip["environmentVariables"]["SELFWARE_SIM_SHEET"], "invisible_forces_coach"
        )

    def test_04_parse_wave12_logs_pass_and_missing_or_nonzero_egress_fail_closed(self) -> None:
        all_flags = {flag: True for flag in w12.REQUIRED_WAVE12_ASSERTION_FLAGS}
        android_payload = {
            "suite": "wave12_frontier_shield_outage_and_care_android",
            "platform": "android",
            "device_model": "SM-X210",
            "cloud_egress_bytes": 0,
            "zero_egress_verified": True,
            "touch_target_violations_count": 0,
            "clipped_elements_count": 0,
        }
        android_payload.update(all_flags)
        android_log = (
            "I/Wave12FrontierTest: SELFWARE_WAVE12_FRONTIER_SHIELD_RECEIPT:"
            + json.dumps(android_payload)
        )
        pa = w12.parse_wave12_logs([android_log], platform="android")
        self.assertTrue(pa["zero_egress_verified"])
        self.assertTrue(pa["all_wave12_assertions_verified"])
        for flag in w12.REQUIRED_WAVE12_ASSERTION_FLAGS:
            self.assertTrue(pa[flag])
        self.assertEqual(pa["violations"], [])

        ios_log = (
            "SELFWARE_WAVE12_FRONTIER_SHIELD_RECEIPT:"
            + json.dumps(
                {
                    "suite": "wave12_frontier_shield_outage_and_care_ios",
                    "platform": "ios",
                    "ambient_egress_bytes": 0,
                    "cloud_egress_bytes": 0,
                    "zero_egress_verified": True,
                    "assertions": dict(
                        all_flags,
                        clipped_elements_count=0,
                        touch_target_violations_count=0,
                    ),
                }
            )
        )
        pi = w12.parse_wave12_logs([ios_log], platform="ios")
        self.assertTrue(pi["zero_egress_verified"])
        self.assertTrue(pi["all_wave12_assertions_verified"])
        self.assertTrue(pi["non_nfc_tablet_qr_care_verified"])

        # Non-zero egress or failed non-NFC QR check MUST fail closed
        bad_log = (
            "TrafficStats UID TX delta=64 B\n"
            + android_log.replace(
                '"non_nfc_tablet_qr_care_verified": true',
                '"non_nfc_tablet_qr_care_verified": false',
            )
        )
        pbad = w12.parse_wave12_logs([bad_log], platform="android")
        self.assertFalse(pbad["zero_egress_verified"])
        self.assertFalse(pbad["all_wave12_assertions_verified"])
        self.assertFalse(pbad["non_nfc_tablet_qr_care_verified"])
        self.assertGreaterEqual(len(pbad["violations"]), 2)

    def test_05_credential_sanitization_and_dry_run_honesty_and_png(self) -> None:
        raw = "https://bsuser_secret:bskey_topsecret123@api-cloud.browserstack.com/app"
        red = w12.sanitize_text(raw, user="bsuser_secret", key="bskey_topsecret123")
        self.assertNotIn("bsuser_secret", red)
        self.assertNotIn("bskey_topsecret123", red)

        with tempfile.TemporaryDirectory() as td:
            out_dir = pathlib.Path(td) / "wave12_dry"
            rc = w12.main(["--dry-run", "--output-dir", str(out_dir)])
            self.assertEqual(rc, 0)
            summary = json.loads((out_dir / "summary.json").read_text(encoding="utf-8"))
            self.assertEqual(summary["mode"], "dry-run")
            self.assertEqual(summary["trust_state"], "dry_run_plan_only")
            self.assertEqual(summary["concurrency_limit"], 2)
            self.assertEqual(summary["devices_total"], 4)
            png_path = pathlib.Path(summary["contact_sheet"]["path"])
            self.assertTrue(png_path.is_file())
            self.assertEqual(png_path.read_bytes()[:8], b"\x89PNG\r\n\x1a\n")


if __name__ == "__main__":
    unittest.main()
