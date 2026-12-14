#!/usr/bin/env python3
"""Hermetic bare-venv unit tests for `scripts/build_fox_wax_seal_animations_showcase.py`."""
from __future__ import annotations

import json
from pathlib import Path
import sys
import tempfile
import unittest

TESTS_DIR = Path(__file__).resolve().parent
SCRIPTS_DIR = TESTS_DIR.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import build_fox_wax_seal_animations_showcase as mod  # noqa: E402
import run_browserstack_realworld_conditions as bsrw  # noqa: E402


class TestFoxWaxSealAnimationsShowcase(unittest.TestCase):
    def test_wax_contour_and_fox_geometry_match_mobile_contracts(self) -> None:
        pts = mod.wax_contour_points()
        self.assertEqual(len(pts), 96)
        self.assertEqual(mod.SCALLOP_LOBES, 12)
        self.assertEqual(len(mod.FOX_HEAD_OUTLINE), 10)
        for x, y in pts:
            self.assertTrue(0.0 < x < 1.0)
            self.assertTrue(0.0 < y < 1.0)
        for x, y in mod.FOX_HEAD_OUTLINE:
            self.assertTrue(0.20 <= x <= 0.80)
            self.assertTrue(0.20 <= y <= 0.80)

    def test_generate_showcase_html_wcag_zero_tracker_and_valid_png(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            rep = mod.generate_showcase(Path(td))
            self.assertTrue(rep["ok"])
            self.assertEqual(rep["wax_palettes"], 4)
            self.assertEqual(rep["device_signatures"], 8)
            html_path = Path(rep["html_path"])
            png_path = Path(rep["png_preview"]["path"])
            self.assertTrue(html_path.is_file())
            self.assertTrue(png_path.is_file())
            raw_png = png_path.read_bytes()
            self.assertTrue(raw_png.startswith(b"\x89PNG\r\n\x1a\n"))
            self.assertGreater(len(raw_png), 4000)

            html_text = html_path.read_text(encoding="utf-8")
            self.assertIn("connect-src 'none'", html_text)
            self.assertIn("prefers-reduced-motion", html_text)
            audit = bsrw.audit_html_file(html_path, strict_headings=True)
            self.assertTrue(audit["passed"], json.dumps(audit["findings"], indent=2))
            self.assertEqual(audit["critical_count"], 0, audit["findings"])
            self.assertEqual(audit["high_count"], 0, audit["findings"])
            self.assertEqual(audit["moderate_advisories_count"], 0, audit["findings"])
            self.assertEqual(audit["trust_state"], "static_wcag_zero_tracker_verified")
            self.assertTrue(audit["privacy_zero_tracker"]["zero_third_party_trackers_and_cdns"])


if __name__ == "__main__":
    unittest.main()
