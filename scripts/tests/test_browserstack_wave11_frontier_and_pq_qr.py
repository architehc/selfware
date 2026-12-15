#!/usr/bin/env python3
"""Hermetic bare-venv unit tests for BrowserStack Wave 11 Frontier & SWPQP1 10-QR runner."""

from __future__ import annotations

import json
import pathlib
import sys
import tempfile
import unittest

SCRIPTS_DIR = pathlib.Path(__file__).resolve().parents[1]
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import run_browserstack_wave11_frontier_and_pq_qr as w11  # noqa: E402


class BrowserStackWave11RunnerTests(unittest.TestCase):
    def test_01_batch_size_clamped_to_two(self) -> None:
        self.assertEqual(w11.clamp_batch_size(1), 1)
        self.assertEqual(w11.clamp_batch_size(2), 2)
        self.assertEqual(w11.clamp_batch_size(10), 2)
        self.assertEqual(w11.clamp_batch_size(0), 1)

    def test_02_target_slots_cover_dg5_dg6_lowram_and_ios_and_flagship(self) -> None:
        ids = [s.slot_id for s in w11.TARGET_DEVICE_SLOTS]
        self.assertEqual(
            ids,
            [
                "android_floor_tablet_dg5",
                "android_budget_motog_dg6",
                "android_lowram_midtier_dg5_dg6",
                "android_flagship_dg7_dg8",
                "ios_compact_dg2",
                "ios_flagship_dg3_dg4",
            ],
        )
        resolved = w11.resolve_device_slots(w11.TARGET_DEVICE_SLOTS, None, allow_unverified=True)
        self.assertEqual(len(resolved), 6)
        self.assertEqual(resolved[0]["device_group"], "dg5_android_floor_tablet")
        android_batches = w11.plan_execution_batches(resolved, "android", batch_size=5)
        ios_batches = w11.plan_execution_batches(resolved, "ios", batch_size=5)
        self.assertEqual(len(android_batches), 2)
        self.assertLessEqual(len(android_batches[0]), 2)
        self.assertLessEqual(len(android_batches[1]), 2)
        self.assertEqual(len(ios_batches), 1)
        self.assertLessEqual(len(ios_batches[0]), 2)

    def test_03_build_payload_android_and_ios_airplane_normalization(self) -> None:
        ap = w11.build_wave11_build_payload(
            platform="android",
            devices=["Samsung Galaxy A54-13.0", "Google Pixel 9 Pro-15.0", "Extra-14.0"],
            network_profile="airplane-mode",
        )
        self.assertEqual(len(ap["devices"]), 2)
        self.assertEqual(ap["networkProfile"], "airplane-mode")
        self.assertEqual(
            ap["class"],
            ["design.selfware.substrate.Wave11FrontierLowRamAndPqQrInstrumentedTest"],
        )

        ip = w11.build_wave11_build_payload(
            platform="ios",
            devices=["iPhone 16e-18", "iPhone 16 Pro-18"],
            network_profile="airplane-mode",
        )
        self.assertEqual(ip["networkProfile"], "no-network")
        self.assertEqual(
            ip["only-testing"],
            ["SelfwareSubstrateRealDeviceUITests/Wave11FrontierAndPqQrRealDeviceUITests"],
        )
        self.assertEqual(
            ip["environmentVariables"]["SELFWARE_SIM_SHEET"], "invisible_forces_coach"
        )

    def test_04_parse_wave11_logs_android_and_ios_pass_and_tamper_egress_fail_closed(self) -> None:
        android_log = (
            "I/Wave11FrontierPqQrTest: SELFWARE_WAVE11_FRONTIER_PQQR_RECEIPT:"
            + json.dumps(
                {
                    "suite": "wave11_frontier_low_ram_and_pqqr_android",
                    "platform": "android",
                    "device_model": "SM-A546B",
                    "cloud_egress_bytes": 0,
                    "zero_egress_verified": True,
                    "dg5_low_ram_turboquant_verified": True,
                    "swpqp1_10qr_roundtrip_and_tamper_verified": True,
                    "top5_frontier_cards_verified": True,
                    "touch_target_violations_count": 0,
                    "clipped_elements_count": 0,
                }
            )
        )
        pa = w11.parse_wave11_logs([android_log], platform="android")
        self.assertTrue(pa["zero_egress_verified"])
        self.assertTrue(pa["dg5_low_ram_turboquant_verified"])
        self.assertTrue(pa["swpqp1_10qr_roundtrip_and_tamper_verified"])
        self.assertTrue(pa["top5_frontier_cards_verified"])
        self.assertEqual(pa["violations"], [])

        ios_log = (
            "SELFWARE_WAVE11_FRONTIER_PQQR_RECEIPT:"
            + json.dumps(
                {
                    "suite": "wave11_frontier_and_pqqr_ios",
                    "platform": "ios",
                    "ambient_egress_bytes": 0,
                    "cloud_egress_bytes": 0,
                    "zero_egress_verified": True,
                    "assertions": {
                        "dg5_low_ram_turboquant_verified": True,
                        "swpqp1_10qr_roundtrip_and_tamper_verified": True,
                        "top5_frontier_cards_verified": True,
                        "clipped_elements_count": 0,
                        "touch_target_violations_count": 0,
                        "zero_cloud_egress": True,
                    },
                }
            )
        )
        pi = w11.parse_wave11_logs([ios_log], platform="ios")
        self.assertTrue(pi["zero_egress_verified"])
        self.assertTrue(pi["swpqp1_10qr_roundtrip_and_tamper_verified"])

        # Non-zero egress or failed QR assertion MUST fail closed
        bad_log = (
            "TrafficStats UID TX delta=128 B\n"
            + android_log.replace('"swpqp1_10qr_roundtrip_and_tamper_verified": true', '"swpqp1_10qr_roundtrip_and_tamper_verified": false')
        )
        pbad = w11.parse_wave11_logs([bad_log], platform="android")
        self.assertFalse(pbad["zero_egress_verified"])
        self.assertFalse(pbad["swpqp1_10qr_roundtrip_and_tamper_verified"])
        self.assertGreaterEqual(len(pbad["violations"]), 2)

    def test_05_credential_sanitization_and_dry_run_honesty_and_png(self) -> None:
        raw = "https://bsuser_secret:bskey_topsecret123@api-cloud.browserstack.com/app"
        red = w11.sanitize_text(raw, user="bsuser_secret", key="bskey_topsecret123")
        self.assertNotIn("bsuser_secret", red)
        self.assertNotIn("bskey_topsecret123", red)

        with tempfile.TemporaryDirectory() as td:
            out_dir = pathlib.Path(td) / "wave11_dry"
            rc = w11.main(["--dry-run", "--output-dir", str(out_dir)])
            self.assertEqual(rc, 0)
            summary = json.loads((out_dir / "summary.json").read_text(encoding="utf-8"))
            self.assertEqual(summary["mode"], "dry-run")
            self.assertEqual(summary["trust_state"], "dry_run_plan_only")
            self.assertEqual(summary["concurrency_limit"], 2)
            self.assertEqual(summary["devices_total"], 6)
            png_path = pathlib.Path(summary["contact_sheet"]["path"])
            self.assertTrue(png_path.is_file())
            self.assertEqual(png_path.read_bytes()[:8], b"\x89PNG\r\n\x1a\n")


if __name__ == "__main__":
    unittest.main()
