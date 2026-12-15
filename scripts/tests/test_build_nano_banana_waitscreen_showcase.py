import ast
import json
from pathlib import Path
import struct
import sys
import tempfile
import unittest

REPO_ROOT = Path(__file__).resolve().parents[2]
SCRIPTS_DIR = REPO_ROOT / "scripts"
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import build_nano_banana_waitscreen_showcase as nb  # noqa: E402


class TestNanoBananaWaitscreenShowcase(unittest.TestCase):
    def test_wcag_aaa_luminance_separation_and_mineral_hsv_audit(self) -> None:
        report = nb.audit_all_scenes_colorimetry()
        self.assertTrue(report["all_wcag_aaa_passed"])
        self.assertEqual(report["neon_hsv_violations"], 0)
        self.assertGreaterEqual(report["day_night_luminance_separation"], 0.72)

        expected_ids = (
            "kaleido_fox_wax_press_day",
            "nocturne_astrolabe_fox_night",
            "tensor_prism_chronograph",
        )
        for scene_id in expected_ids:
            self.assertIn(scene_id, report["scenes"])
            scene_metrics = report["scenes"][scene_id]
            self.assertGreaterEqual(scene_metrics["primary_text_contrast"], 13.5)
            self.assertGreaterEqual(scene_metrics["muted_text_contrast"], 7.0)
            self.assertGreaterEqual(scene_metrics["min_non_text_contrast"], 3.0)

        self.assertFalse(nb.is_mineral_luxury_safe("#FF00FF"))
        self.assertFalse(nb.is_mineral_luxury_safe("#39FF14"))
        self.assertFalse(nb.is_mineral_luxury_safe("#00FFFF"))

    def test_deterministic_keyframe_geometry_and_reduce_motion_freeze(self) -> None:
        telemetry = nb.compute_keyframe_telemetry()
        self.assertEqual(set(telemetry.keys()), {"t_0.00", "t_0.25", "t_0.50", "t_0.75"})

        for kf in nb.KEYFRAMES:
            calipers = nb.radial_calipers(kf)
            self.assertEqual(len(calipers), 8)
            self.assertEqual(calipers, nb.radial_calipers(kf))
            for cal in calipers:
                px, py = cal["pivot"]
                nx, ny = cal["needle_tip"]
                self.assertTrue(0.0 <= px <= 1.0 and 0.0 <= py <= 1.0)
                self.assertTrue(0.0 <= nx <= 1.0 and 0.0 <= ny <= 1.0)

            gears = nb.planetary_escapement_gears(kf)
            self.assertEqual(len(gears), 8)
            for gear in gears:
                gx, gy = gear["center"]
                self.assertTrue(0.0 <= gx <= 1.0 and 0.0 <= gy <= 1.0)

            facets = nb.origami_fox_crest_facets(kf)
            self.assertEqual(len(facets), 14)
            for facet in facets:
                self.assertGreaterEqual(len(facet["vertices"]), 3)
                for vx, vy in facet["vertices"]:
                    self.assertTrue(0.35 <= vx <= 0.65 and 0.35 <= vy <= 0.65)

            shock_r = nb.wax_shockwave_radius(kf)
            self.assertTrue(0.16 <= shock_r <= 0.36)

            ribbons = nb.prism_dispersion_ribbons(kf, phase_progress=0.8)
            self.assertEqual(len(ribbons), 4)

        g0 = nb.planetary_escapement_gears(0.0)[0]
        g25 = nb.planetary_escapement_gears(0.25)[0]
        self.assertNotEqual(g0["center"], g25["center"])
        self.assertLess(g25["orbit_angle_rad"], g0["orbit_angle_rad"])

        self.assertAlmostEqual(nb.resolve_phase(0.14, reduce_motion=True), 0.25)
        self.assertAlmostEqual(nb.resolve_phase(0.88, reduce_motion=True), 0.25)
        self.assertAlmostEqual(nb.resolve_phase(0.61, thermal_critical=True), 0.25)
        self.assertAlmostEqual(
            nb.resolve_phase(0.14, reduce_motion=True, deterministic_phase_override=0.75),
            0.75,
        )

    def test_build_showcase_writes_valid_png_summary_and_copies_plates(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            plates_src = tmp_path / "plates_src"
            plates_src.mkdir(parents=True, exist_ok=True)
            dummy_jpg = plates_src / "nano_banana_kaleido_fox_wax_press_day_test.jpg"
            dummy_jpg.write_bytes(b"\xff\xd8\xff\xe0JFIF\x00\xff\xd9")

            out_dir = tmp_path / "out_showcase"
            summary = nb.build_showcase(out_dir=out_dir, plates_source_dir=plates_src)

            png_path = out_dir / "nano_banana_4frame_kinetic_storyboard.png"
            self.assertTrue(png_path.is_file())
            png_bytes = png_path.read_bytes()
            self.assertTrue(png_bytes.startswith(b"\x89PNG\r\n\x1a\n"))
            width, height = struct.unpack(">II", png_bytes[16:24])
            self.assertEqual((width, height), (1160, 620))

            summary_path = out_dir / "summary.json"
            self.assertTrue(summary_path.is_file())
            loaded = json.loads(summary_path.read_text(encoding="utf-8"))
            self.assertEqual(
                loaded["scene_wire_ids"],
                [
                    "kaleido_fox_wax_press_day",
                    "nocturne_astrolabe_fox_night",
                    "tensor_prism_chronograph",
                ],
            )
            self.assertEqual(len(loaded["copied_nano_banana_plates"]), 1)
            self.assertTrue((out_dir / dummy_jpg.name).is_file())
            self.assertTrue((out_dir / "index.html").is_file())
            self.assertEqual(summary["telemetry_strip"], nb.TELEMETRY_STRIP_TEXT)

    def test_cross_platform_kotlin_swift_and_python39_fstring_hygiene(self) -> None:
        kt_file = (
            REPO_ROOT
            / "mobile/android/SelfwareSubstrate/app/src/main/java/design/selfware/substrate/ui/NanoBananaKineticWaitScreenKit.kt"
        )
        swift_file = (
            REPO_ROOT
            / "mobile/ios/SelfwareSubstrate/Sources/SelfwareSubstrateUI/NanoBananaKineticWaitScreenKit.swift"
        )
        self.assertTrue(kt_file.is_file())
        self.assertTrue(swift_file.is_file())
        kt_src = kt_file.read_text(encoding="utf-8")
        swift_src = swift_file.read_text(encoding="utf-8")

        # Compose P3 rule: .background(surface) appears before .safeDrawingPadding() on the root modifier chain
        self.assertRegex(
            kt_src,
            r"\.fillMaxSize\(\)\s+\.background\(surface\)\s+\.safeDrawingPadding\(\)",
        )

        required_tokens = (
            "kaleido_fox_wax_press_day",
            "nocturne_astrolabe_fox_night",
            "tensor_prism_chronograph",
            "nano_banana_wait_studio_root",
            "nano_banana_kinetic_canvas",
            "nano_banana_tab_day",
            "nano_banana_tab_night",
            "nano_banana_tab_prism",
            "nano_banana_stamp_trigger",
            "nano_banana_telemetry_strip",
            "nano_banana_close_button",
            "CALM ARCHIVAL 0.5x",
            "HOROLOGICAL FLASH 1.0x",
            "OVERDRIVE STAMP 1.6x",
            "STAMP FOX SEAL",
            nb.TELEMETRY_STRIP_TEXT,
            nb.CANONICAL_HYDRATION_TRAIL,
        )
        for token in required_tokens:
            self.assertIn(token, kt_src, f"Missing token in Kotlin kit: {token}")
            self.assertIn(token, swift_src, f"Missing token in SwiftUI kit: {token}")

        # Verify Python 3.9+ AST validity across showcase builder and test file
        for py_path in (
            SCRIPTS_DIR / "build_nano_banana_waitscreen_showcase.py",
            Path(__file__).resolve(),
        ):
            src = py_path.read_text(encoding="utf-8")
            ast.parse(src, filename=str(py_path))


if __name__ == "__main__":
    unittest.main()
