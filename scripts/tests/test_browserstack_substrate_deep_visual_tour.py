#!/usr/bin/env python3
"""Hermetic bare-venv unit tests for BrowserStack 10-Device Substrate Deep Visual Tour."""

from __future__ import annotations

import json
import pathlib
import sys
import tempfile
import unittest

SCRIPTS_DIR = pathlib.Path(__file__).resolve().parents[1]
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import run_browserstack_substrate_deep_visual_tour as tour  # noqa: E402


class SubstrateDeepVisualTourTests(unittest.TestCase):
    def test_01_ten_diverse_device_slots_capped_batches(self) -> None:
        self.assertEqual(len(tour.TARGET_DEVICE_SLOTS), 10)
        and_slots = [s for s in tour.TARGET_DEVICE_SLOTS if s.platform == "android"]
        ios_slots = [s for s in tour.TARGET_DEVICE_SLOTS if s.platform == "ios"]
        self.assertEqual(len(and_slots), 6)
        self.assertEqual(len(ios_slots), 4)
        resolved = tour.resolve_device_slots(tour.TARGET_DEVICE_SLOTS, None, allow_unverified=True)
        self.assertEqual(len(tour.ifc.plan_execution_batches(resolved, "android", batch_size=9)), 3)
        self.assertEqual(len(tour.ifc.plan_execution_batches(resolved, "ios", batch_size=9)), 2)

    def test_02_parse_tour_logs_and_fail_closed_on_egress_or_missing_screen(self) -> None:
        flags = {f: True for f in tour.REQUIRED_TOUR_FLAGS}
        payload = dict(
            flags,
            suite="substrate_full_app_deep_visual_tour_android",
            platform="android",
            screens_verified_count=9,
            dark_light_luminance_delta=0.34,
            touch_target_violations_count=0,
            clipped_elements_count=0,
            ambient_egress_bytes=0,
            cloud_egress_bytes=0,
            zero_egress_verified=True,
        )
        ok = tour.parse_tour_logs([f"{tour.RECEIPT_MARKER}{json.dumps(payload)}"])
        self.assertTrue(ok["zero_egress_verified"])
        self.assertTrue(ok["all_tour_screens_verified"])
        self.assertEqual(ok["screens_verified_count"], 9)

        bad = tour.parse_tour_logs(
            ["TrafficStats UID TX delta=32 B", f"{tour.RECEIPT_MARKER}{json.dumps(payload)}"]
        )
        self.assertFalse(bad["zero_egress_verified"])
        self.assertFalse(bad["all_tour_screens_verified"])

    def test_03_dry_run_and_frame_visual_health_forensics(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            out_dir = pathlib.Path(td) / "tour_dry"
            rc = tour.main(["--dry-run", "--output-dir", str(out_dir)])
            self.assertEqual(rc, 0)
            summary = json.loads((out_dir / "summary.json").read_text(encoding="utf-8"))
            self.assertEqual(summary["trust_state"], "dry_run_plan_only")
            self.assertEqual(summary["devices_total"], 10)
            png_p = pathlib.Path(summary["master_contact_sheet"]["path"])
            self.assertTrue(png_p.is_file())
            health = tour.analyze_frame_visual_health(png_p)
            self.assertTrue(health["non_blank_healthy"])
            self.assertGreater(health["cropped_width_px"], 1000)


if __name__ == "__main__":
    unittest.main()
