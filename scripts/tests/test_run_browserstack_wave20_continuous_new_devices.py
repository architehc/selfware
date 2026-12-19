#!/usr/bin/env python3
"""Stdlib unit tests for `scripts/run_browserstack_wave20_continuous_new_devices.py`."""
from __future__ import annotations

import json
import pathlib
import sys
import tempfile
import unittest

SCRIPT_DIR = pathlib.Path(__file__).resolve().parents[1]
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

import audit_browserstack_visual_integrity as vis_audit  # noqa: E402
import run_browserstack_wave20_continuous_new_devices as wave20  # noqa: E402


def _make_patterned_png(width: int, height: int, base_rgb: tuple[int, int, int], accent_rgb: tuple[int, int, int]) -> bytes:
    rows: list[bytes] = []
    for y in range(height):
        row = bytearray()
        for x in range(width):
            if (x // 8 + y // 8) % 5 == 0:
                r, g, b = accent_rgb
            else:
                r, g, b = base_rgb
            row.extend((r, g, b))
        rows.append(bytes(row))
    return vis_audit.encode_png_bytes(width, height, b"".join(rows), color_type=2)


class TestWave20ContinuousNewDevices(unittest.TestCase):
    def test_clamp_batch_size_and_ipad_isolation(self) -> None:
        self.assertEqual(wave20.clamp_batch_size(5), 2)
        self.assertEqual(wave20.clamp_batch_size(0), 1)

        slots = wave20.build_slots_from_device_keys(
            [
                "iPhone 16 Pro-18",
                "iPad Air 13 2025-18",
                "iPad Pro 11 2025-26",
                "Google Pixel 11-17.0",
            ],
            catalog=None,
            allow_unverified=True,
        )
        ios_batches = wave20.plan_wave20_batches(slots, "ios", batch_size=2)
        self.assertEqual(len(ios_batches), 2)
        self.assertEqual([s["resolved_device"] for s in ios_batches[0]], ["iPhone 16 Pro-18"])
        self.assertEqual(
            [s["resolved_device"] for s in ios_batches[1]],
            ["iPad Air 13 2025-18", "iPad Pro 11 2025-26"],
        )

    def test_build_wave20_payload_android_and_ios18_unprofiled(self) -> None:
        android_payload = wave20.build_wave20_payload(
            platform="android",
            devices=["Google Pixel 11-17.0", "Google Pixel 11 Pro-17.0", "Samsung Galaxy S25-15.0"],
            app_url="bs://app123",
            test_suite_url="bs://suite123",
            network_profile="airplane-mode",
            batch_index=1,
        )
        self.assertEqual(len(android_payload["devices"]), 2)
        self.assertEqual(android_payload["class"], list(wave20.ANDROID_TEST_CLASSES))
        self.assertIn("networkProfile", android_payload)

        ipad_payload = wave20.build_wave20_payload(
            platform="ios",
            devices=["iPad Pro 11 2025-26"],
            app_url="bs://ipa123",
            test_suite_url="bs://runner123",
            network_profile="airplane-mode",
            batch_index=2,
        )
        self.assertNotIn("networkProfile", ipad_payload)
        self.assertEqual(ipad_payload["only-testing"], list(wave20.IOS_ONLY_TESTING))

    def test_parse_wave20_logs_and_green_cta_gate(self) -> None:
        assertions = {k: True for k in wave20.REQUIRED_COMMON_ASSERTIONS}
        assertions["cta_bright_green_pixels"] = 0
        assertions["day_night_luma_delta"] = 0.41
        receipt = {
            "testcase_name": "test01Wave20ContinuousNewDeviceEightFramesVisualAuditZeroEgress",
            "zero_egress_verified": True,
            "cloud_egress_bytes": 0,
            "ambient_egress_bytes": 0,
            "violations": [],
            "assertions": assertions,
        }
        raw = json.dumps(receipt)
        mid = len(raw) // 2
        logs = [
            f"I/Wave20NewDevices: SELFWARE_WAVE20_RECEIPT_PART:1/2:{raw[:mid]}",
            f"I/Wave20NewDevices: SELFWARE_WAVE20_RECEIPT_PART:2/2:{raw[mid:]}",
        ]
        parsed = wave20.parse_wave20_logs(logs)
        self.assertTrue(parsed["receipt_found"])
        self.assertTrue(parsed["zero_egress_verified"])
        self.assertTrue(parsed["all_wave20_assertions_verified"])
        self.assertEqual(parsed["cta_bright_green_pixels"], 0)

        assertions_bad = dict(assertions)
        assertions_bad["cta_bright_green_pixels"] = 14
        bad_rec = dict(receipt, assertions=assertions_bad)
        parsed_bad = wave20.parse_wave20_logs([f"SELFWARE_WAVE20_RECEIPT:{json.dumps(bad_rec)}"])
        self.assertFalse(parsed_bad["all_wave20_assertions_verified"])

    def test_visual_integrity_day_night_polarity_evaluation(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            shots = pathlib.Path(td)
            day_png = shots / "01_v0920_shell_search_filter_and_kaleido_day.png"
            night_png = shots / "02_v0920_nocturne_night_global_persistence.png"
            day_png.write_bytes(_make_patterned_png(96, 160, (244, 239, 228), (42, 38, 32)))
            night_png.write_bytes(_make_patterned_png(96, 160, (16, 18, 16), (220, 210, 185)))

            res = wave20.evaluate_wave20_screenshots_visual_integrity([day_png, night_png])
            self.assertEqual(res["audited_frames_count"], 2)
            self.assertTrue(res["all_frames_visually_healthy"], msg=str(res))
            self.assertGreater(res["measured_png_day_night_luma_delta"], 0.30)

            # Invert night PNG into light theme -> must fail polarity audit
            night_png.write_bytes(_make_patterned_png(96, 160, (244, 239, 228), (42, 38, 32)))
            res_bad = wave20.evaluate_wave20_screenshots_visual_integrity([day_png, night_png])
            self.assertFalse(res_bad["all_frames_visually_healthy"])

    def test_dry_run_writes_honest_summary_and_report(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            out_dir = pathlib.Path(td) / "out"
            rc = wave20.main(["--dry-run", "--wave-size", "4", "--output-dir", str(out_dir)])
            self.assertEqual(rc, 0)
            summary = json.loads((out_dir / "summary.json").read_text(encoding="utf-8"))
            self.assertEqual(summary["trust_state"], "dry_run_plan_only")
            self.assertEqual(summary["devices_total"], 4)
            self.assertTrue((out_dir / "report.md").is_file())


if __name__ == "__main__":
    unittest.main()
