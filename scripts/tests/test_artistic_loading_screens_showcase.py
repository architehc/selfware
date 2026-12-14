#!/usr/bin/env python3
"""Hermetic bare-venv stdlib unit tests for `scripts/build_artistic_loading_screens_showcase.py`."""
from __future__ import annotations

import json
import math
from pathlib import Path
import struct
import sys
import tempfile
import unittest
import zlib

TESTS_DIR = Path(__file__).resolve().parent
SCRIPTS_DIR = TESTS_DIR.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import build_artistic_loading_screens_showcase as mod  # noqa: E402
import run_browserstack_realworld_conditions as bsrw  # noqa: E402


class TestArtisticLoadingScreensShowcase(unittest.TestCase):
    def test_six_canvas_styles_have_exact_wire_ids(self) -> None:
        self.assertEqual(len(mod.CANVAS_STYLES), 6)
        wire_ids = [s["wire_id"] for s in mod.CANVAS_STYLES]
        self.assertEqual(
            wire_ids,
            [
                "model_cold_load_hawq",
                "voice_thinking_morph",
                "pq_signing_attestation",
                "lean4_formal_verification",
                "vision_ocr_sensor_dsp",
                "app_builder_migration",
            ],
        )

    def test_all_six_math_evaluators_are_deterministic_bounded_and_distinct(self) -> None:
        phases = (0.0, 0.13, 0.25, 0.5, 0.77, 0.99)
        phase0_sigs = set()
        for style in mod.CANVAS_STYLES:
            sid = style["id"]
            for ph in phases:
                pts1 = mod.sample_primary_path(sid, ph, reduce_motion=False)
                pts2 = mod.sample_primary_path(sid, ph, reduce_motion=False)
                self.assertEqual(pts1, pts2)
                self.assertGreaterEqual(len(pts1), 16)
                for x, y in pts1:
                    self.assertTrue(0.0 <= x <= 1.0, f"{sid} x out of bounds: {x}")
                    self.assertTrue(0.0 <= y <= 1.0, f"{sid} y out of bounds: {y}")
            t0 = mod.sample_primary_path(sid, 0.0, reduce_motion=False)
            t1 = mod.sample_primary_path(sid, 0.37, reduce_motion=False)
            self.assertNotEqual(t0, t1, f"{sid} failed to animate across phases")
            phase0_sigs.add(tuple(t0))
        self.assertEqual(len(phase0_sigs), 6)

    def test_reduce_motion_freezes_every_style_with_zero_oscillation(self) -> None:
        for style in mod.CANVAS_STYLES:
            sid = style["id"]
            p0 = mod.sample_primary_path(sid, 0.0, reduce_motion=True)
            p1 = mod.sample_primary_path(sid, 0.37, reduce_motion=True)
            p2 = mod.sample_primary_path(sid, 0.89, reduce_motion=True)
            p_nan = mod.sample_primary_path(sid, math.nan, reduce_motion=True)
            self.assertEqual(p0, p1)
            self.assertEqual(p1, p2)
            self.assertEqual(p0, p_nan)

    def test_generate_showcase_html_strict_wcag_zero_url_and_960x640_png(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            rep = mod.generate_showcase(Path(td))
            self.assertTrue(rep["ok"])
            self.assertEqual(rep["styles_count"], 6)
            self.assertTrue(rep["zero_url_refs"])

            html_path = Path(rep["html_path"])
            png_path = Path(rep["png_storyboard"]["path"])
            self.assertTrue(html_path.is_file())
            self.assertTrue(png_path.is_file())

            html_text = html_path.read_text(encoding="utf-8")
            self.assertNotIn("url(", html_text.lower())
            self.assertIn("connect-src 'none'", html_text)
            self.assertIn("@media (prefers-reduced-motion: reduce)", html_text)
            self.assertIn("indeterminate", html_text.lower())
            self.assertIn("0 B Cloud Egress", html_text)
            for style in mod.CANVAS_STYLES:
                self.assertIn(style["wire_id"], html_text)

            # Verify strict WCAG + zero-tracker audit (0 critical, 0 high, 0 moderate)
            audit = bsrw.audit_html_file(html_path, strict_headings=True)
            self.assertTrue(audit["passed"], json.dumps(audit["findings"], indent=2))
            self.assertEqual(audit["critical_count"], 0, audit["findings"])
            self.assertEqual(audit["high_count"], 0, audit["findings"])
            self.assertEqual(audit["moderate_advisories_count"], 0, audit["findings"])
            self.assertEqual(audit["trust_state"], "static_wcag_zero_tracker_verified")
            self.assertTrue(audit["has_zero_egress_csp"])
            self.assertTrue(audit["privacy_zero_tracker"]["zero_third_party_trackers_and_cdns"])
            self.assertEqual(audit["color_contrast_tokens"]["pairs_failing"], 0)
            self.assertGreaterEqual(audit["color_contrast_tokens"]["pairs_passing"], 27)

            # Verify PNG signature, exact 960x640 IHDR, and distinct colorful rendering in all 6 panels
            raw_png = png_path.read_bytes()
            self.assertTrue(raw_png.startswith(b"\x89PNG\r\n\x1a\n"))
            self.assertEqual(raw_png[12:16], b"IHDR")
            width, height = struct.unpack(">II", raw_png[16:24])
            self.assertEqual((width, height), (960, 640))
            self.assertGreater(len(raw_png), 40_000)

            # Decode IDAT and verify every one of the 6 panels contains rich non-uniform pixels
            idat_len = struct.unpack(">I", raw_png[33:37])[0]
            self.assertEqual(raw_png[37:41], b"IDAT")
            decompressed = zlib.decompress(raw_png[41 : 41 + idat_len])
            stride = 1 + width * 3
            self.assertEqual(len(decompressed), stride * height)
            for idx in range(6):
                col, row = idx % 3, idx // 3
                x0 = 18 + col * (296 + 18) + 20
                y0 = 66 + row * (272 + 18) + 20
                colors = set()
                for y in range(y0, y0 + 160, 4):
                    row_off = y * stride + 1
                    for x in range(x0, x0 + 250, 4):
                        off = row_off + x * 3
                        colors.add((decompressed[off], decompressed[off + 1], decompressed[off + 2]))
                self.assertGreater(len(colors), 12, f"Panel {idx + 1} lacks colorful artwork diversity")


if __name__ == "__main__":
    unittest.main()
