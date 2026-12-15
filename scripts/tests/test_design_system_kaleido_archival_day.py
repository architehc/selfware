#!/usr/bin/env python3
"""Hermetic stdlib unit tests for `scripts/design_system_kaleido_archival_day.py`."""
from __future__ import annotations

import ast
import copy
import json
from pathlib import Path
import sys
import tempfile
import tokenize
import unittest

SCRIPT_DIR = Path(__file__).resolve().parent.parent
REPO_ROOT = SCRIPT_DIR.parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

import design_system_kaleido_archival_day as kaleido  # noqa: E402

ALLOWED_STDLIB_MODULES = {
    "__future__",
    "argparse",
    "ast",
    "colorsys",
    "copy",
    "io",
    "json",
    "math",
    "pathlib",
    "re",
    "struct",
    "sys",
    "tempfile",
    "tokenize",
    "typing",
    "unittest",
    "zlib",
}


class KaleidoArchivalDayDesignSystemTests(unittest.TestCase):
    def test_01_surface_tokens_match_specification(self) -> None:
        surfaces = kaleido.KALEIDO_ARCHIVAL_DAY_TOKENS["surfaces"]
        self.assertEqual(surfaces["canvas_vellum"], "#F4EFE4")
        self.assertEqual(surfaces["plate_surface"], "#FAF7F0")
        self.assertEqual(surfaces["plate_alt"], "#EAE3D2")
        self.assertEqual(surfaces["seal_relief_white"], "#FFFFFF")

    def test_02_ink_and_architectural_rule_tokens_match_specification(self) -> None:
        inks = kaleido.KALEIDO_ARCHIVAL_DAY_TOKENS["inks"]
        self.assertEqual(inks["ink_primary"], "#161513")
        self.assertEqual(inks["ink_secondary"], "#3D3932")
        self.assertEqual(inks["rule_sharp"], "#1B1917")
        self.assertEqual(inks["rule_hairline"], "#756D5E")
        self.assertEqual(inks["arch_outer_ink"], "#181614")
        self.assertEqual(inks["arch_inner_rule"], "#8A8170")

    def test_03_mineral_pigments_match_specification(self) -> None:
        pigments = kaleido.KALEIDO_ARCHIVAL_DAY_TOKENS["mineral_pigments"]
        self.assertEqual(pigments["cinnabar_wax"]["hex"], "#A62B22")
        self.assertEqual(pigments["prussian_cobalt"]["hex"], "#19445C")
        self.assertEqual(pigments["verdigris_patina"]["hex"], "#1E5647")
        self.assertEqual(pigments["ochre_brass"]["hex"], "#6E4B11")

    def test_04_wcag_relative_luminance_reference_points(self) -> None:
        self.assertAlmostEqual(kaleido.relative_luminance("#000000"), 0.0, places=6)
        self.assertAlmostEqual(kaleido.relative_luminance("#FFFFFF"), 1.0, places=6)
        self.assertAlmostEqual(kaleido.contrast_ratio("#000000", "#FFFFFF"), 21.0, places=5)
        self.assertGreater(
            kaleido.relative_luminance("#FAF7F0"),
            kaleido.relative_luminance("#F4EFE4"),
        )

    def test_05_ink_primary_exceeds_wcag_aaa_14_8(self) -> None:
        cr = kaleido.contrast_ratio("#161513", "#FAF7F0")
        self.assertGreaterEqual(cr, 14.8)
        self.assertGreaterEqual(kaleido.contrast_ratio("#161513", "#F4EFE4"), 15.0)

    def test_06_ink_secondary_exceeds_wcag_aaa_9_4(self) -> None:
        cr = kaleido.contrast_ratio("#3D3932", "#FAF7F0")
        self.assertGreaterEqual(cr, 9.4)
        self.assertGreaterEqual(kaleido.contrast_ratio("#3D3932", "#F4EFE4"), 9.4)

    def test_07_rule_sharp_and_hairline_exceed_border_contrast_gates(self) -> None:
        self.assertGreaterEqual(kaleido.contrast_ratio("#1B1917", "#FAF7F0"), 13.5)
        self.assertGreaterEqual(kaleido.contrast_ratio("#756D5E", "#FAF7F0"), 3.8)
        self.assertGreaterEqual(kaleido.contrast_ratio("#756D5E", "#F4EFE4"), 3.8)

    def test_08_cinnabar_wax_contrast_on_vellum_and_white_relief(self) -> None:
        self.assertGreaterEqual(kaleido.contrast_ratio("#A62B22", "#FAF7F0"), 5.8)
        self.assertGreaterEqual(kaleido.contrast_ratio("#FFFFFF", "#A62B22"), 6.7)
        self.assertGreaterEqual(kaleido.contrast_ratio("#FFFFFF", "#A62B22"), 7.0)

    def test_09_cobalt_verdigris_and_brass_exceed_aaa_with_paired_vellum_ink(self) -> None:
        self.assertGreaterEqual(kaleido.contrast_ratio("#FAF7F0", "#19445C"), 8.9)
        self.assertGreaterEqual(kaleido.contrast_ratio("#FAF7F0", "#1E5647"), 7.6)
        self.assertGreaterEqual(kaleido.contrast_ratio("#FAF7F0", "#6E4B11"), 7.2)

    def test_10_mineral_pigments_pass_kaleido_cfa_saturation_and_zero_neon_glare(self) -> None:
        for name, pmeta in kaleido.KALEIDO_ARCHIVAL_DAY_TOKENS["mineral_pigments"].items():
            optics = kaleido.measure_mineral_pigment_optics(pmeta["hex"])
            self.assertLessEqual(
                optics["kaleido_cfa_hsv_saturation"],
                0.68,
                msg=f"{name} exceeded Kaleido-3 CFA HSV saturation ceiling",
            )
            self.assertLessEqual(optics["srgb_chroma"], 0.68)
            self.assertLessEqual(optics["max_channel_8bit"], 215.0)

    def test_11_verify_kaleido_day_tokens_passes_and_fails_closed_on_bad_token(self) -> None:
        good = kaleido.verify_kaleido_day_tokens()
        self.assertTrue(good["passed"])
        self.assertEqual(good["violations"], [])

        mutated = copy.deepcopy(kaleido.KALEIDO_ARCHIVAL_DAY_TOKENS)
        mutated["mineral_pigments"]["cinnabar_wax"]["hex"] = "#FF00FF"
        bad = kaleido.verify_kaleido_day_tokens(mutated)
        self.assertFalse(bad["passed"])
        self.assertGreater(len(bad["violations"]), 0)

    def test_12_zero_pill_sharp_edge_geometry_laws_defined(self) -> None:
        geom = kaleido.KALEIDO_ARCHIVAL_DAY_TOKENS["geometry_laws"]
        self.assertEqual(geom["allowed_corner_radii_px"], [0, 2])
        self.assertFalse(geom["glassmorphism_blur_allowed"])
        dbl = geom["double_hairline_border"]
        self.assertEqual((dbl["outer_px"], dbl["outer_hex"]), (1, "#181614"))
        self.assertEqual((dbl["vellum_gap_px"], dbl["vellum_gap_hex"]), (2, "#F4EFE4"))
        self.assertEqual((dbl["inner_px"], dbl["inner_hex"]), (1, "#8A8170"))
        sh = geom["letterpress_shadow"]
        self.assertEqual((sh["offset_x_px"], sh["offset_y_px"], sh["blur_px"]), (2, 2, 0))
        self.assertGreaterEqual(geom["min_tap_plate_dp"], 48)
        self.assertGreaterEqual(geom["min_tap_plate_pt"], 44)

    def test_13_css_linter_accepts_sharp_0px_2px_and_hard_letterpress_shadows(self) -> None:
        valid_css = """
        .ledger { border: 1px solid #1B1917; border-radius: 0px; }
        .plate { border-radius: 2px; box-shadow: 2px 2px 0px #161513; backdrop-filter: none; }
        """
        res = kaleido.lint_kaleido_archival_css(valid_css)
        self.assertTrue(res["passed"])
        self.assertEqual(res["violation_count"], 0)

    def test_14_css_linter_rejects_bubbly_saas_rounded_corners_and_pills(self) -> None:
        for bad_radius in ("8px", "16px", "999px", "0.75rem", "50%", "3px"):
            res = kaleido.lint_kaleido_archival_css(f".pill {{ border-radius: {bad_radius}; }}")
            self.assertFalse(res["passed"], msg=f"Should reject border-radius: {bad_radius}")
            self.assertEqual(res["violations"][0]["rule"], "zero_pill_sharp_corner_radius")

    def test_15_css_linter_rejects_backdrop_filter_glassmorphism(self) -> None:
        res1 = kaleido.lint_kaleido_archival_css(".glass { backdrop-filter: blur(16px); }")
        res2 = kaleido.lint_kaleido_archival_css(".glass { -webkit-backdrop-filter: blur(10px); }")
        self.assertFalse(res1["passed"])
        self.assertFalse(res2["passed"])

    def test_16_css_linter_rejects_gaussian_filter_blur_and_blurred_box_shadow(self) -> None:
        res_blur = kaleido.lint_kaleido_archival_css(".glow { filter: blur(6px); }")
        self.assertFalse(res_blur["passed"])
        res_shadow = kaleido.lint_kaleido_archival_css(".card { box-shadow: 0px 8px 24px #161513; }")
        self.assertFalse(res_shadow["passed"])
        self.assertEqual(res_shadow["violations"][0]["rule"], "hard_letterpress_zero_blur_shadow")

    def test_17_css_linter_rejects_external_urls_and_remote_fonts(self) -> None:
        res_http = kaleido.lint_kaleido_archival_css('@import url("https://fonts.googleapis.com/css2?family=Inter");')
        self.assertFalse(res_http["passed"])
        rules = {v["rule"] for v in res_http["violations"]}
        self.assertIn("zero_external_network_urls", rules)

    def test_18_dual_register_bitmap_fonts_have_exact_glyph_matrices(self) -> None:
        for ch, rows in kaleido._FONT_SERIF_7X9.items():
            self.assertEqual(len(rows), 9, msg=f"Serif glyph {ch!r} height != 9")
            for r in rows:
                self.assertEqual(len(r), 7, msg=f"Serif glyph {ch!r} width != 7")
        for ch, rows in kaleido._FONT_MONO_5X7.items():
            self.assertEqual(len(rows), 7, msg=f"Mono glyph {ch!r} height != 7")
            for r in rows:
                self.assertEqual(len(r), 5, msg=f"Mono glyph {ch!r} width != 5")

    def test_19_png_encoder_and_crc_inspector_detect_corruption(self) -> None:
        tiny = kaleido.encode_png_rgb(4, 3, bytes([244, 239, 228] * 12))
        meta = kaleido.inspect_png_bytes(tiny)
        self.assertEqual((meta["width"], meta["height"]), (4, 3))
        self.assertEqual(meta["chunks"][0], "IHDR")
        self.assertEqual(meta["chunks"][-1], "IEND")

        corrupted = bytearray(tiny)
        corrupted[-6] ^= 0xFF
        with self.assertRaises(ValueError):
            kaleido.inspect_png_bytes(bytes(corrupted))

    def test_20_render_4screen_showcase_png_1800x1160_with_zero_overlaps(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            out_png = Path(tmp) / "showcase.png"
            report = kaleido.render_kaleido_day_4screen_png(out_png)
            self.assertTrue(out_png.is_file())
            self.assertEqual((report["width"], report["height"]), (1800, 1160))
            self.assertEqual(len(report["screens_rendered"]), 4)
            audit = report["layout_audit"]
            self.assertTrue(audit["passed"])
            self.assertEqual(audit["clip_errors"], [])
            self.assertEqual(audit["overlap_errors"], [])
            self.assertEqual(audit["plate_errors"], [])
            self.assertGreaterEqual(audit["tap_plate_count"], 8)
            self.assertGreater(audit["text_box_count"], 120)

    def test_21_layout_verifier_catches_overlap_clip_and_small_tap_plate(self) -> None:
        boxes = [
            {"text": "A", "screen": "s1", "x0": 20, "y0": 20, "x1": 80, "y1": 40},
            {"text": "B", "screen": "s1", "x0": 60, "y0": 25, "x1": 120, "y1": 45},
        ]
        plates = [
            {
                "id": "tiny_btn",
                "screen": "s1",
                "x0": 20,
                "y0": 100,
                "w": 40,
                "h": 36,
                "corner_radius_px": 2,
                "shadow_blur_px": 0,
            }
        ]
        viewports = {"s1": (15, 15, 100, 200)}
        audit = kaleido.verify_rendered_layout(boxes, plates, viewports, 1800, 1160)
        self.assertFalse(audit["passed"])
        self.assertEqual(len(audit["overlap_errors"]), 1)
        self.assertEqual(len(audit["clip_errors"]), 1)
        self.assertEqual(len(audit["plate_errors"]), 1)

    def test_22_preview_html_is_self_contained_strict_csp_and_lint_clean(self) -> None:
        html = kaleido.build_kaleido_day_preview_html()
        self.assertIn("default-src 'none'", html)
        self.assertIn("style-src 'unsafe-inline'", html)
        self.assertIn("SPEAK TO BECOME", html)
        self.assertIn("127.0.0.1:8787 RUST", html)
        self.assertIn("127.0.0.1:11434 OLLAMA", html)
        self.assertIn("OPENROUTER ZDR", html)
        self.assertIn("[DENY]", html)
        self.assertIn("SEALED ON SILICON", html)
        self.assertIn("ML-DSA-65", html)
        lint = kaleido.lint_kaleido_archival_css(html)
        self.assertTrue(lint["passed"])

    def test_23_end_to_end_bundle_generation_and_cli_verify_only(self) -> None:
        self.assertEqual(kaleido.main(["--verify-only"]), 0)
        with tempfile.TemporaryDirectory() as tmp:
            out_dir = Path(tmp) / "bundle"
            rc = kaleido.main(["--out-dir", str(out_dir)])
            self.assertEqual(rc, 0)
            summary_file = out_dir / "summary.json"
            png_file = out_dir / "kaleido_archival_day_4screen_showcase.png"
            html_file = out_dir / "kaleido_day_preview.html"
            self.assertTrue(summary_file.is_file())
            self.assertTrue(png_file.is_file())
            self.assertTrue(html_file.is_file())
            data = json.loads(summary_file.read_text(encoding="utf-8"))
            self.assertTrue(data["all_gates_passed"])

    def test_24_hermetic_stdlib_imports_and_zero_fstring_backslashes(self) -> None:
        targets = [
            SCRIPT_DIR / "design_system_kaleido_archival_day.py",
            Path(__file__).resolve(),
        ]
        for path in targets:
            src = path.read_text(encoding="utf-8")
            tree = ast.parse(src, filename=str(path))
            for node in ast.walk(tree):
                if isinstance(node, ast.Import):
                    for alias in node.names:
                        top = alias.name.split(".")[0]
                        if top != "design_system_kaleido_archival_day":
                            self.assertIn(top, ALLOWED_STDLIB_MODULES, msg=f"Non-stdlib import {top} in {path.name}")
                elif isinstance(node, ast.ImportFrom) and node.module:
                    top = node.module.split(".")[0]
                    if top != "design_system_kaleido_archival_day":
                        self.assertIn(top, ALLOWED_STDLIB_MODULES, msg=f"Non-stdlib import {top} in {path.name}")

            # Verify 0 backslashes inside f-string tokens for Python 3.9-3.11 compatibility
            with path.open("rb") as fh:
                for tok in tokenize.tokenize(fh.readline):
                    if tok.type == tokenize.STRING:
                        prefix = tok.string.split('"', 1)[0].split("'", 1)[0].lower()
                        if "f" in prefix:
                            self.assertNotIn(
                                "\\",
                                tok.string,
                                msg=f"Backslash inside f-string in {path.name}:{tok.start[0]}",
                            )

    def test_25_design_spec_markdown_documents_all_studies_day_night_and_laws(self) -> None:
        spec_path = REPO_ROOT / "docs" / "mobile" / "DESIGN_SPEC_KALEIDO_EINK_DAY_NIGHT.md"
        self.assertTrue(spec_path.is_file())
        content = spec_path.read_text(encoding="utf-8")
        for required_phrase in (
            "Florentine Letterpress Folio",
            "Swiss Horological Instrument",
            "Kyoto Mineral Woodblock",
            "Venetian Cartographic Ledger",
            "kaleido_archival_day",
            "nocturne_intaglio_night",
            "#F4EFE4",
            "#FAF7F0",
            "#161513",
            "#A62B22",
            "#19445C",
            "#1E5647",
            "#6E4B11",
            "2px 2px 0px",
            "48dp",
        ):
            self.assertIn(required_phrase, content)


if __name__ == "__main__":
    unittest.main()
