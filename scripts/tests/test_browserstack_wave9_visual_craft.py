#!/usr/bin/env python3
"""Unit tests for BrowserStack Wave 9 Real-Device Visual Craft harness (stdlib-only)."""

from __future__ import annotations

import base64
import json
import os
import pathlib
import sys
import tempfile
import unittest

SCRIPTS_DIR = pathlib.Path(__file__).resolve().parents[1]
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import run_browserstack_wave9_visual_craft as wave9  # noqa: E402


class TestBrowserStackWave9VisualCraft(unittest.TestCase):
    def test_credentials_from_mcp_config_and_strict_sanitization(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            cfg_path = pathlib.Path(td) / "mcp_config.json"
            cfg_path.write_text(
                json.dumps(
                    {
                        "mcpServers": {
                            "browserstack": {
                                "env": {
                                    "BROWSERSTACK_USERNAME": "alice_user",
                                    "BROWSERSTACK_ACCESS_KEY": "secret_key_999",
                                }
                            }
                        }
                    }
                ),
                encoding="utf-8",
            )
            old_env = {k: os.environ.pop(k, None) for k in ("BROWSERSTACK_USERNAME", "BROWSERSTACK_ACCESS_KEY", "BS_USER", "BS_KEY")}
            try:
                u, k = wave9.load_browserstack_credentials((cfg_path,))
                self.assertEqual(u, "alice_user")
                self.assertEqual(k, "secret_key_999")
            finally:
                for ek, ev in old_env.items():
                    if ev is not None:
                        os.environ[ek] = ev

            b64 = base64.b64encode(b"alice_user:secret_key_999").decode("ascii")
            dirty = (
                f"https://alice_user:secret_key_999@api.browserstack.com/x?auth_token=tok123&Signature=sig999 "
                f"Authorization: Basic {b64} key=secret_key_999"
            )
            clean = wave9.sanitize_text(dirty, "alice_user", "secret_key_999")
            self.assertNotIn("alice_user", clean)
            self.assertNotIn("secret_key_999", clean)
            self.assertNotIn(b64, clean)
            self.assertNotIn("tok123", clean)
            self.assertNotIn("sig999", clean)

    def test_device_catalog_resolution_and_concurrency_batches(self) -> None:
        raw_catalog = [
            {"os": "ios", "device": "iPhone 16e", "os_version": "18.3", "realMobile": True},
            {"os": "ios", "device": "iPhone 16 Pro Max", "os_version": "18", "realMobile": True},
            {"os": "ios", "device": "iPad Air 13 2025", "os_version": "18", "realMobile": True},
            {"os": "android", "device": "Google Pixel 10 Pro", "os_version": "16.0", "realMobile": True},
            {"os": "android", "device": "Samsung Galaxy S25 Ultra", "os_version": "15.0", "realMobile": True},
            {"os": "android", "device": "Samsung Galaxy Tab S10 Plus", "os_version": "15.0", "realMobile": True},
        ]
        catalog = wave9.parse_devices_catalog(raw_catalog)
        resolved = wave9.resolve_device_slots(wave9.TARGET_DEVICE_SLOTS, catalog)
        self.assertEqual(len(resolved), 6)
        by_slot = {r["slot_id"]: r for r in resolved}
        self.assertEqual(by_slot["ios_iphone_16e"]["resolved_device"], "iPhone 16e-18.3")
        self.assertEqual(by_slot["ios_iphone_16_pro_max"]["resolved_device"], "iPhone 16 Pro Max-18")
        self.assertEqual(by_slot["android_pixel_10_pro"]["resolved_device"], "Google Pixel 10 Pro-16.0")

        ios_batches = wave9.plan_execution_batches(resolved, "ios", batch_size=99)
        self.assertEqual(len(ios_batches), 2)
        self.assertTrue(ios_batches[0][1])  # Wave7+Wave9 iPhone 16e batch
        self.assertEqual(len(ios_batches[0][0]), 1)
        self.assertFalse(ios_batches[1][1])
        self.assertEqual(len(ios_batches[1][0]), 2)
        for batch_slots, _ in ios_batches:
            self.assertLessEqual(len(batch_slots), wave9.MAX_CONCURRENT_SESSIONS)

        and_batches = wave9.plan_execution_batches(resolved, "android", batch_size=2)
        self.assertEqual([len(b[0]) for b in and_batches], [2, 1])

    def test_receipt_parsing_and_zero_egress_enforcement(self) -> None:
        good_log = (
            'I/Wave9: SELFWARE_WAVE9_RECEIPT:{"suite":"wave9_loading_gallery_android","ambient_egress_bytes":0,'
            '"assertions":{"loading_canvases_verified_count":6},"milestones":[{"name":"01_shot","elapsed_sec":1.2}]}\n'
            "I/Wave9: TrafficStats UID TX delta=0 B (Wave9LoadingGallery)\n"
        )
        parsed_ok = wave9.parse_wave9_logs([good_log])
        self.assertEqual(len(parsed_ok["wave9_receipts"]), 1)
        self.assertEqual(parsed_ok["ambient_egress_bytes"], 0)
        self.assertTrue(parsed_ok["zero_egress_verified"])

        bad_log = (
            'I/Wave9: SELFWARE_WAVE9_RECEIPT:{"suite":"wave9_test","ambient_egress_bytes":128}\n'
            "I/Wave9: TrafficStats UID TX delta=128 B (leak)\n"
        )
        parsed_bad = wave9.parse_wave9_logs([bad_log])
        self.assertEqual(parsed_bad["ambient_egress_bytes"], 128)
        self.assertFalse(parsed_bad["zero_egress_verified"])

    def test_pure_stdlib_png_decode_and_contact_sheet_composition(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            td_p = pathlib.Path(td)
            # Generate two synthetic RGB PNGs (dark & light) using stdlib encoder
            dark_rgb = bytes([20, 30, 48] * (80 * 140))
            light_rgb = bytes([235, 240, 248] * (80 * 140))
            p1 = td_p / "01_wave9_loading_gallery_all6.png"
            p2 = td_p / "08_wave9_sculptor_light_nordic_frosted.png"
            p1.write_bytes(wave9.encode_png_rgb(80, 140, dark_rgb))
            p2.write_bytes(wave9.encode_png_rgb(80, 140, light_rgb))

            d1 = wave9.decode_png_bytes(p1.read_bytes())
            d2 = wave9.decode_png_bytes(p2.read_bytes())
            self.assertEqual((d1.width, d1.height), (80, 140))
            y1, _ = wave9.measure_image_luma(d1)
            y2, _ = wave9.measure_image_luma(d2)
            self.assertGreater(y2 - y1, 0.70)

            # Verify black pillarbox trimming on square MP4-like frames
            padded = bytearray()
            for _ in range(100):
                padded.extend(bytes([0, 0, 0] * 25 + [220, 225, 230] * 50 + [0, 0, 0] * 25))
            pimg = wave9.DecodedImage(width=100, height=100, rgb=bytes(padded))
            cropped = wave9.crop_black_pillarbox(pimg)
            self.assertEqual((cropped.width, cropped.height), (50, 100))
            ay, _ = wave9.measure_active_screen_luma(pimg)
            self.assertGreater(ay, 0.80)

            rec = {
                "slot_id": "ios_iphone_16e",
                "platform": "ios",
                "device_key": "iPhone 16e-18.3",
                "session_status": "passed",
                "testcases_passed": 5,
                "testcases_total": 5,
                "zero_egress_verified": True,
                "screenshot_paths": [str(p1), str(p2)],
            }
            sheet_path = td_p / "wave9_real_device_visual_contact_sheet.png"
            meta = wave9.render_visual_contact_sheet([rec], sheet_path, mode="live")
            self.assertTrue(sheet_path.is_file())
            self.assertGreater(meta["width"], 900)
            self.assertGreater(meta["height"], 500)
            self.assertEqual(wave9.inspect_png_header(sheet_path.read_bytes()), (meta["width"], meta["height"]))

    def test_dry_run_cli_outputs_honest_artifacts(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            out_dir = pathlib.Path(td) / "out"
            rc = wave9.main(["--dry-run", "--output-dir", str(out_dir)])
            self.assertEqual(rc, 0)
            summary = json.loads((out_dir / "summary.json").read_text(encoding="utf-8"))
            self.assertEqual(summary["mode"], "dry-run")
            self.assertEqual(summary["trust_state"], "dry_run_plan_only")
            self.assertEqual(summary["devices_total"], 6)
            self.assertEqual(summary["concurrency_limit"], 2)
            self.assertTrue((out_dir / "report.md").is_file())
            self.assertTrue((out_dir / "wave9_real_device_visual_contact_sheet.png").is_file())


if __name__ == "__main__":
    unittest.main()
