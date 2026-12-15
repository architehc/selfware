#!/usr/bin/env python3
"""Unit tests for Selfware's Nocturne Intaglio Night E-Ink Design System & Day/Night Comparator.

100% Python 3.9+ standard library ONLY (`unittest`, `ast`, `json`, `pathlib`, `tempfile`).
"""
from __future__ import annotations

import ast
import json
from pathlib import Path
import sys
import tempfile
import unittest

SCRIPT_DIR = Path(__file__).resolve().parent.parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

import design_system_nocturne_intaglio_night as ds  # noqa: E402


class NocturneIntaglioNightDesignSystemTests(unittest.TestCase):
    """Comprehensive verification suite (>= 24 tests) for Nocturne Intaglio Night."""

    def test_01_flagship_token_hex_identities(self) -> None:
        tok = ds.NOCTURNE_INTAGLIO_NIGHT_SPEC["tokens"]
        self.assertEqual(tok["canvas_obsidian"], "#101210")
        self.assertEqual(tok["plate_surface"], "#171A17")
        self.assertEqual(tok["plate_alt"], "#1F231F")
        self.assertEqual(tok["shadow_intaglio"], "#070807")
        self.assertEqual(tok["ink_primary"], "#ECE6D8")
        self.assertEqual(tok["ink_secondary"], "#BDB5A2")
        self.assertEqual(tok["rule_brass_sharp"], "#7A6C4D")
        self.assertEqual(tok["rule_outer_ink"], "#9C8B65")
        self.assertEqual(tok["sealing_wax_ember"], "#E06D58")
        self.assertEqual(tok["horological_lumen_gold"], "#DFB45A")
        self.assertEqual(tok["mineral_celadon"], "#72BEAA")
        self.assertEqual(tok["slate_ultramarine"], "#85B2D6")

    def test_02_parse_hex_rgb_valid_and_invalid(self) -> None:
        self.assertEqual(ds.parse_hex_rgb("#101210"), (16, 18, 16))
        self.assertEqual(ds.parse_hex_rgb("#ECE6D8"), (236, 230, 216))
        for bad in ("101210", "#FFF", "#GGGGGG", "", "#10121099"):
            with self.assertRaises(ValueError):
                ds.parse_hex_rgb(bad)

    def test_03_relative_luminance_anchors(self) -> None:
        self.assertAlmostEqual(ds.relative_luminance("#000000"), 0.0, places=6)
        self.assertAlmostEqual(ds.relative_luminance("#FFFFFF"), 1.0, places=6)
        self.assertLess(ds.relative_luminance("#101210"), 0.01)
        self.assertGreater(ds.relative_luminance("#F4EFE4"), 0.85)

    def test_04_wcag_primary_and_secondary_ink_aaa_thresholds(self) -> None:
        tok = ds.NOCTURNE_INTAGLIO_NIGHT_SPEC["tokens"]
        c_primary = ds.wcag_contrast_ratio(tok["ink_primary"], tok["plate_surface"])
        c_secondary = ds.wcag_contrast_ratio(tok["ink_secondary"], tok["plate_surface"])
        self.assertGreaterEqual(c_primary, 13.8)
        self.assertGreaterEqual(c_secondary, 8.2)
        self.assertNotEqual(tok["ink_primary"].upper(), "#FFFFFF")

    def test_05_brass_rule_non_text_contrast_wcag_1411(self) -> None:
        tok = ds.NOCTURNE_INTAGLIO_NIGHT_SPEC["tokens"]
        c_brass = ds.wcag_contrast_ratio(tok["rule_brass_sharp"], tok["plate_surface"])
        c_outer = ds.wcag_contrast_ratio(tok["rule_outer_ink"], tok["plate_surface"])
        self.assertGreaterEqual(c_brass, 3.4)
        self.assertGreaterEqual(c_outer, 5.0)

    def test_06_mineral_night_pigments_plate_ink_aaa_thresholds(self) -> None:
        audit = ds.evaluate_theme_audit(ds.NOCTURNE_INTAGLIO_NIGHT_SPEC)
        p = audit["pigments"]
        self.assertGreaterEqual(p["horological_lumen_gold"]["contrast_with_plate_ink"], 9.8)
        self.assertGreaterEqual(p["mineral_celadon"]["contrast_with_plate_ink"], 8.7)
        self.assertGreaterEqual(p["slate_ultramarine"]["contrast_with_plate_ink"], 8.3)
        self.assertGreaterEqual(p["sealing_wax_ember"]["contrast_with_plate_ink"], 6.2)
        self.assertGreaterEqual(p["sealing_wax_ember"]["contrast_vs_canvas"], 5.8)

    def test_07_mineral_night_pigments_vs_surface_or_dark_ink_aaa(self) -> None:
        tok = ds.NOCTURNE_INTAGLIO_NIGHT_SPEC["tokens"]
        for key in ("horological_lumen_gold", "mineral_celadon", "slate_ultramarine"):
            c_vs_surface = ds.wcag_contrast_ratio(tok[key], tok["plate_surface"])
            c_vs_obsidian = ds.wcag_contrast_ratio(tok[key], tok["canvas_obsidian"])
            self.assertGreaterEqual(c_vs_surface, 7.0)
            self.assertGreaterEqual(c_vs_obsidian, 8.3)

    def test_08_circadian_blue_channel_energy_fraction_bounds(self) -> None:
        audit = ds.evaluate_theme_audit(ds.NOCTURNE_INTAGLIO_NIGHT_SPEC)
        self.assertLessEqual(audit["max_primary_blue_fraction"], 0.34)
        for key in (
            "canvas_obsidian",
            "plate_surface",
            "plate_alt",
            "ink_primary",
            "ink_secondary",
            "rule_brass_sharp",
            "rule_outer_ink",
            "sealing_wax_ember",
            "horological_lumen_gold",
        ):
            self.assertLessEqual(audit["token_blue_fractions"][key], 0.34, msg=key)

    def test_09_sharp_intaglio_geometry_invariants(self) -> None:
        for tid, spec in ds.ALL_THEME_SPECS.items():
            g = spec["geometry"]
            self.assertGreaterEqual(g["corner_radius_min_px"], 0, msg=tid)
            self.assertLessEqual(g["corner_radius_max_px"], 2, msg=tid)
            self.assertEqual(g["shadow_offset_x_px"], 2, msg=tid)
            self.assertEqual(g["shadow_offset_y_px"], 2, msg=tid)
            self.assertEqual(g["shadow_blur_px"], 0, msg=tid)
            self.assertFalse(g["pill_bubbles_allowed"], msg=tid)
            self.assertFalse(g["neon_glow_allowed"], msg=tid)

    def test_10_kaleido_3_cfa_pigment_saturation_bounds(self) -> None:
        for tid, spec in ds.ALL_THEME_SPECS.items():
            audit = ds.evaluate_theme_audit(spec)
            self.assertGreaterEqual(audit["kaleido_saturation_min"], 0.15, msg=tid)
            self.assertLessEqual(audit["kaleido_saturation_max"], 0.68, msg=tid)
            self.assertTrue(audit["checks"]["kaleido_saturation_bounded"], msg=tid)

    def test_11_day_vs_night_delta_luminance_exceeds_0_75(self) -> None:
        comp = ds.evaluate_day_vs_night_comparison()
        self.assertEqual(comp["themes"][ds.PAIRED_DAY_THEME_ID]["canvas_hex"], "#F4EFE4")
        self.assertEqual(comp["themes"][ds.THEME_ID]["canvas_hex"], "#101210")
        self.assertGreaterEqual(comp["delta_luminance_canvas"], 0.75)
        self.assertGreaterEqual(comp["delta_luminance_plate_surface"], 0.75)
        self.assertTrue(comp["all_flagship_gates_passed"])

    def test_12_exploratory_sibling_studies_pass_all_audits(self) -> None:
        comp = ds.evaluate_day_vs_night_comparison()
        for study_id in ("kyoto_mineral_woodblock", "cartographic_sepia_slate"):
            self.assertIn(study_id, comp["themes"])
            study_audit = comp["themes"][study_id]
            self.assertTrue(study_audit["all_checks_passed"], msg=study_id)
            self.assertGreaterEqual(study_audit["contrasts"]["ink_primary_vs_surface"], 7.0)
            self.assertGreaterEqual(study_audit["contrasts"]["ink_secondary_vs_surface"], 7.0)
            self.assertGreaterEqual(study_audit["contrasts"]["rule_brass_sharp_vs_surface"], 3.4)

    def test_13_bitmap_font_tables_have_exact_glyph_dimensions(self) -> None:
        for ch, rows in ds._FONT_MONO_5X7.items():
            self.assertEqual(len(rows), 7, msg=f"mono {ch!r}")
            for row in rows:
                self.assertEqual(len(row), 5, msg=f"mono {ch!r} row {row!r}")
                self.assertTrue(set(row).issubset({"0", "1"}))
        for ch, rows in ds._FONT_SERIF_8X11.items():
            self.assertEqual(len(rows), 11, msg=f"serif {ch!r}")
            for row in rows:
                self.assertEqual(len(row), 8, msg=f"serif {ch!r} row {row!r}")
                self.assertTrue(set(row).issubset({"0", "1"}))

    def test_14_wax_contour_12_lobe_geometry_normalized_bounds(self) -> None:
        pts = ds.wax_contour_points(96)
        self.assertEqual(len(pts), 96)
        for x, y in pts:
            self.assertGreater(x, 0.0)
            self.assertLess(x, 1.0)
            self.assertGreater(y, 0.0)
            self.assertLess(y, 1.0)

    def test_15_canvas_clipping_detector_catches_overflowing_text(self) -> None:
        canvas = ds.IntaglioCanvas(120, 60, "#101210")
        canvas.draw_text(10, 10, "OK", (236, 230, 216), bounds=(0, 0, 120, 60))
        self.assertEqual(len(canvas.clipped_labels), 0)
        canvas.draw_text(
            90, 10, "OVERFLOWING TEXT LABEL", (236, 230, 216), bounds=(0, 0, 110, 60)
        )
        self.assertEqual(len(canvas.clipped_labels), 1)

    def test_16_png_encoder_and_crc_inspector_reject_corruption(self) -> None:
        canvas = ds.IntaglioCanvas(32, 24, "#101210")
        png_bytes = ds.encode_png_rgb(32, 24, bytes(canvas.buf))
        meta = ds.inspect_png_bytes(png_bytes)
        self.assertEqual(meta["width"], 32)
        self.assertEqual(meta["height"], 24)
        self.assertEqual(meta["bit_depth"], 8)
        self.assertEqual(meta["color_type"], 2)

        # Flip 1 byte in IHDR payload to trigger CRC-32 failure
        corrupted = bytearray(png_bytes)
        corrupted[20] ^= 0xFF
        with self.assertRaises(ValueError):
            ds.inspect_png_bytes(bytes(corrupted))

    def test_17_pixel_buffer_photometrics_detects_white_and_neon_spikes(self) -> None:
        clean_buf = bytes((16, 18, 16)) * 16
        m_clean = ds.measure_pixel_buffer_photometrics(clean_buf, 4, 4)
        self.assertEqual(m_clean["pure_white_ffffff_pixels"], 0)
        self.assertEqual(m_clean["neon_oversaturated_pixels"], 0)
        self.assertLessEqual(m_clean["area_blue_channel_fraction"], 0.34)

        spiked_buf = bytes((255, 255, 255)) + bytes((0, 255, 64)) + bytes((16, 18, 16)) * 14
        m_spiked = ds.measure_pixel_buffer_photometrics(spiked_buf, 4, 4)
        self.assertEqual(m_spiked["pure_white_ffffff_pixels"], 1)
        self.assertEqual(m_spiked["neon_oversaturated_pixels"], 1)

    def test_18_html_preview_strict_csp_and_zero_external_urls(self) -> None:
        html_doc = ds.build_nocturne_preview_html()
        audit = ds.verify_preview_html(html_doc)
        self.assertTrue(audit["strict_csp_present"])
        self.assertTrue(audit["zero_external_urls"])
        self.assertTrue(audit["all_4_themes_interactive"])
        self.assertNotIn("http://", html_doc.lower())
        self.assertNotIn("https://", html_doc.lower())

    def test_19_html_validator_flags_injected_external_url(self) -> None:
        tainted_html = (
            '<!DOCTYPE html><html><head>'
            '<meta http-equiv="Content-Security-Policy" content="default-src \'none\'; connect-src \'none\'">'
            '<link rel="stylesheet" href="https://fonts.googleapis.com/css">'
            "</head><body></body></html>"
        )
        audit = ds.verify_preview_html(tainted_html)
        self.assertFalse(audit["zero_external_urls"])
        self.assertGreaterEqual(len(audit["external_attr_refs"]), 1)

    def test_20_full_artifact_pipeline_in_tempdir(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            out_dir = Path(tmp) / "nocturne_bundle"
            summary = ds.generate_design_system_artifacts(out_dir)
            self.assertTrue(summary["all_verified"])

            showcase_png = out_dir / "nocturne_intaglio_night_4screen_showcase.png"
            comparison_png = out_dir / "day_vs_night_kaleido_comparison_board.png"
            preview_html = out_dir / "nocturne_night_preview.html"
            summary_json = out_dir / "summary.json"
            report_md = out_dir / "report.md"

            for path in (showcase_png, comparison_png, preview_html, summary_json, report_md):
                self.assertTrue(path.is_file(), msg=str(path))
                self.assertGreater(path.stat().st_size, 512, msg=str(path))

            m1 = ds.inspect_png_bytes(showcase_png.read_bytes())
            self.assertEqual((m1["width"], m1["height"]), (1800, 1160))

            m2 = ds.inspect_png_bytes(comparison_png.read_bytes())
            self.assertEqual((m2["width"], m2["height"]), (1800, 1180))

            loaded_summary = json.loads(summary_json.read_text(encoding="utf-8"))
            self.assertEqual(loaded_summary["flagship_theme_id"], "nocturne_intaglio_night")
            self.assertEqual(
                loaded_summary["artifacts"]["showcase_4screen_png"]["clipped_label_count"], 0
            )
            self.assertEqual(
                loaded_summary["artifacts"]["day_vs_night_comparison_png"]["clipped_label_count"],
                0,
            )

    def test_21_showcase_pixel_buffer_circadian_and_zero_white_invariants(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            out_png = Path(tmp) / "showcase.png"
            receipt = ds.render_nocturne_4screen_showcase_png(out_png)
            self.assertEqual(receipt["clipped_label_count"], 0)
            self.assertEqual(receipt["photometrics"]["pure_white_ffffff_pixels"], 0)
            self.assertEqual(receipt["photometrics"]["neon_oversaturated_pixels"], 0)
            self.assertLessEqual(receipt["photometrics"]["area_blue_channel_fraction"], 0.34)

    def test_22_cli_main_entrypoint_returns_zero(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            rc = ds.main(["--out-dir", str(Path(tmp) / "cli_out")])
            self.assertEqual(rc, 0)

    def test_23_hermetic_stdlib_only_imports_ast_audit(self) -> None:
        allowed_stdlib = {
            "__future__",
            "argparse",
            "ast",
            "colorsys",
            "datetime",
            "hashlib",
            "html",
            "json",
            "math",
            "pathlib",
            "re",
            "struct",
            "sys",
            "tempfile",
            "typing",
            "unittest",
            "zlib",
            "design_system_nocturne_intaglio_night",
        }
        targets = (
            SCRIPT_DIR / "design_system_nocturne_intaglio_night.py",
            Path(__file__).resolve(),
        )
        for py_path in targets:
            tree = ast.parse(py_path.read_text(encoding="utf-8"), filename=str(py_path))
            for node in ast.walk(tree):
                if isinstance(node, ast.Import):
                    for alias in node.names:
                        root_mod = alias.name.split(".")[0]
                        self.assertIn(root_mod, allowed_stdlib, msg=f"{py_path}: {alias.name}")
                elif isinstance(node, ast.ImportFrom) and node.module:
                    root_mod = node.module.split(".")[0]
                    self.assertIn(root_mod, allowed_stdlib, msg=f"{py_path}: {node.module}")

    def test_24_zero_backslashes_inside_fstring_expressions(self) -> None:
        targets = (
            SCRIPT_DIR / "design_system_nocturne_intaglio_night.py",
            Path(__file__).resolve(),
        )
        for py_path in targets:
            src = py_path.read_text(encoding="utf-8")
            lines = src.splitlines()
            tree = ast.parse(src, filename=str(py_path))
            for node in ast.walk(tree):
                if isinstance(node, ast.JoinedStr):
                    for val in node.values:
                        if isinstance(val, ast.FormattedValue):
                            seg = ast.get_source_segment(src, val) or ""
                            self.assertNotIn(
                                "\\",
                                seg,
                                msg=f"Backslash inside f-string in {py_path}:{val.lineno} -> {lines[val.lineno - 1]}",
                            )


if __name__ == "__main__":
    unittest.main()
