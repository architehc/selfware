#!/usr/bin/env python3
"""Unit tests for `scripts/generate_mirage_ui_segmentation_dataset.py`.

100% Python 3.9+ standard-library only — verified inside a fresh `--without-pip` bare venv.
Strictly CPU-only, hermetic (uses `tempfile.TemporaryDirectory`), zero network calls.
"""

from __future__ import annotations

import hashlib
import json
import pathlib
import struct
import sys
import tempfile
import unittest
import zlib
from typing import Any, Dict, List


SCRIPTS_DIR = pathlib.Path(__file__).resolve().parent.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import generate_mirage_ui_segmentation_dataset as mod  # noqa: E402


def _make_minimal_png_bytes(
    width: int,
    height: int,
    bit_depth: int = 8,
    color_type: int = 2,
    corrupt_crc: bool = False,
) -> bytes:
    """Construct a valid minimal PNG file header (signature + IHDR + IEND) using stdlib only."""
    sig = b"\x89PNG\r\n\x1a\n"
    ihdr_body = struct.pack(">IIBBBBB", width, height, bit_depth, color_type, 0, 0, 0)
    ihdr_crc = zlib.crc32(b"IHDR" + ihdr_body) & 0xFFFFFFFF
    if corrupt_crc:
        ihdr_crc ^= 0xDEADBEEF
    ihdr_chunk = struct.pack(">I", 13) + b"IHDR" + ihdr_body + struct.pack(">I", ihdr_crc)
    iend_crc = zlib.crc32(b"IEND") & 0xFFFFFFFF
    iend_chunk = struct.pack(">I", 0) + b"IEND" + struct.pack(">I", iend_crc)
    return sig + ihdr_chunk + iend_chunk


class TestPngIhdrParser(unittest.TestCase):
    def test_valid_png_headers_across_resolutions_and_color_types(self) -> None:
        cases = [
            (800, 800, 8, 2, "rgb"),
            (380, 824, 8, 2, "rgb"),
            (768, 1024, 8, 6, "rgba"),
            (414, 896, 8, 0, "grayscale"),
        ]
        for w, h, bd, ct, expected_name in cases:
            raw = _make_minimal_png_bytes(w, h, bd, ct)
            hdr = mod.parse_png_ihdr_bytes(raw)
            self.assertEqual(hdr.width, w)
            self.assertEqual(hdr.height, h)
            self.assertEqual(hdr.bit_depth, bd)
            self.assertEqual(hdr.color_type, ct)
            self.assertEqual(hdr.color_type_name, expected_name)
            self.assertTrue(hdr.crc_valid)

    def test_corrupt_crc_flagged(self) -> None:
        raw = _make_minimal_png_bytes(360, 800, corrupt_crc=True)
        hdr = mod.parse_png_ihdr_bytes(raw)
        self.assertEqual((hdr.width, hdr.height), (360, 800))
        self.assertFalse(hdr.crc_valid)

    def test_invalid_png_inputs_raise_value_error(self) -> None:
        with self.assertRaises(ValueError):
            mod.parse_png_ihdr_bytes(b"short")
        with self.assertRaises(ValueError):
            mod.parse_png_ihdr_bytes(b"NOT_A_PNG" + b"\x00" * 40)
        with self.assertRaises(ValueError):
            mod.parse_png_ihdr_bytes(_make_minimal_png_bytes(0, 800))
        with self.assertRaises(ValueError):
            mod.parse_png_ihdr_bytes(_make_minimal_png_bytes(360, 800, color_type=5))

    def test_parse_png_ihdr_file_computes_sha256_and_size(self) -> None:
        raw = _make_minimal_png_bytes(414, 896)
        with tempfile.TemporaryDirectory() as tmp:
            p = pathlib.Path(tmp) / "sample.png"
            p.write_bytes(raw)
            hdr, size, digest = mod.parse_png_ihdr_file(p)
            self.assertEqual((hdr.width, hdr.height), (414, 896))
            self.assertEqual(size, len(raw))
            self.assertEqual(digest, hashlib.sha256(raw).hexdigest())


class TestLetterboxAndMaskGeometry(unittest.TestCase):
    def test_letterbox_512_round_trip_exact(self) -> None:
        for w, h in ((360, 800), (375, 812), (800, 800), (840, 1180), (1024, 768)):
            lb = mod.compute_letterbox_512(w, h, 512)
            self.assertGreater(lb.scale, 0.0)
            self.assertGreaterEqual(lb.pad_x, 0.0)
            self.assertGreaterEqual(lb.pad_y, 0.0)
            self.assertAlmostEqual(lb.scaled_width + 2.0 * lb.pad_x, 512.0, places=4)
            self.assertAlmostEqual(lb.scaled_height + 2.0 * lb.pad_y, 512.0, places=4)
            for sx, sy in ((0.0, 0.0), (w / 2.0, h / 2.0), (float(w), float(h)), (17.5, 123.25)):
                cx, cy = lb.src_to_canvas(sx, sy)
                self.assertGreaterEqual(cx, -1e-6)
                self.assertLessEqual(cx, 512.0 + 1e-6)
                self.assertGreaterEqual(cy, -1e-6)
                self.assertLessEqual(cy, 512.0 + 1e-6)
                rx, ry = lb.canvas_to_src(cx, cy)
                self.assertAlmostEqual(rx, sx, places=5)
                self.assertAlmostEqual(ry, sy, places=5)

    def test_letterbox_rejects_non_positive_dims(self) -> None:
        with self.assertRaises(ValueError):
            mod.compute_letterbox_512(0, 800)
        with self.assertRaises(ValueError):
            mod.compute_letterbox_512(360, -10)

    def test_polygon_128_strict_bounds_and_chamfer(self) -> None:
        test_boxes = [
            (0.0, 0.0, 512.0, 512.0),
            (0.0, 0.0, 2.0, 2.0),
            (510.0, 510.0, 512.0, 512.0),
            (100.0, 80.0, 412.0, 320.0),
        ]
        for box in test_boxes:
            for chamfer in (0, 1, 2, 3):
                poly = mod.box_512_to_polygon_128(box, chamfer=chamfer)
                self.assertIn(len(poly), (4, 8))
                for x, y in poly:
                    self.assertIsInstance(x, int)
                    self.assertIsInstance(y, int)
                    self.assertGreaterEqual(x, 0)
                    self.assertLessEqual(x, 127)
                    self.assertGreaterEqual(y, 0)
                    self.assertLessEqual(y, 127)
        # Large box with chamfer=2 yields an 8-vertex rounded-rect polygon
        poly8 = mod.box_512_to_polygon_128((64.0, 64.0, 320.0, 256.0), chamfer=2)
        self.assertEqual(len(poly8), 8)

    def test_proto_5x5_window_bounds(self) -> None:
        for cx, cy in ((0.0, 0.0), (256.0, 256.0), (512.0, 512.0)):
            w = mod.point_512_to_proto_5x5_window(cx, cy)
            self.assertEqual(w["window_size"], 5)
            bx1, by1, bx2, by2 = w["bounds_128"]
            self.assertTrue(0 <= bx1 <= bx2 <= 127)
            self.assertTrue(0 <= by1 <= by2 <= 127)


class TestCatalogSpatialGraphAndDefects(unittest.TestCase):
    def test_canonical_catalog_cardinalities(self) -> None:
        self.assertEqual(len(mod.CANONICAL_ARCHETYPES), 100)
        self.assertEqual(len({a.id for a in mod.CANONICAL_ARCHETYPES}), 100)
        self.assertEqual(len(mod.CANONICAL_PALETTES), 10)
        self.assertEqual(len(mod.CANONICAL_VIEWPORTS), 5)
        self.assertEqual(len(mod.CANONICAL_UI_CLASSES), 14)
        self.assertEqual(len(mod.CANONICAL_SPATIAL_RELATIONS), 8)
        self.assertEqual(len(mod.CANONICAL_SEMANTIC_SLOTS), 7)
        self.assertEqual(len(mod.CANONICAL_DEFECT_TYPES), 4)
        self.assertEqual(len(mod.CANONICAL_DEVICE_GROUPS), 12)

    def test_all_14_ui_classes_and_spatial_invariants(self) -> None:
        # Use a fast 10-archetype subset across all 5 viewports to verify every class & relation
        subset_arch = mod.CANONICAL_ARCHETYPES[:10]
        subset_pal = mod.CANONICAL_PALETTES[:2]
        ora_res, ora_meta = mod.run_oracle_for_all_archetype_palettes(
            subset_arch, subset_pal, oracle_bin=None, allow_python_fallback=True
        )
        self.assertEqual(ora_meta["oracle_backend"], "pure_python_parametric_fallback")
        self.assertEqual(ora_meta["combinations_passed"], 20)

        rows = mod.generate_track_b_parametric_rows(
            oracle_results=ora_res,
            archetypes=subset_arch,
            palettes=subset_pal,
            viewports=mod.CANONICAL_VIEWPORTS,
            defect_negatives_per_type=4,
        )
        ui_classes_seen = set()
        relations_seen = set()
        defects_seen = set()

        for r in rows:
            self.assertTrue(r["untrusted_ocr"])
            self.assertEqual(r["cloud_egress_bytes"], 0)
            self.assertEqual(mod.audit_record_for_secrets_and_taint(r), [])

            rel_pairs = {(rel["src"], rel["rel"], rel["dst"]) for rel in r["relations"]}
            for src, rel_name, dst in rel_pairs:
                relations_seen.add(rel_name)
                if rel_name == "above":
                    self.assertIn((dst, "below", src), rel_pairs)
                elif rel_name == "left_of":
                    self.assertIn((dst, "right_of", src), rel_pairs)

            for el in r["elements"]:
                ui_classes_seen.add(el["ui_class"])
                bx1, by1, bx2, by2 = el["bbox_norm"]
                self.assertTrue(0.0 <= bx1 <= bx2 <= 1.0)
                self.assertTrue(0.0 <= by1 <= by2 <= 1.0)
                for px, py in el["mask_polygon_128"]:
                    self.assertTrue(0 <= px <= 127 and 0 <= py <= 127)

            if not r["is_defect_negative"]:
                self.assertEqual(r["defects"], [])
                self.assertFalse(any(rel["rel"] == "overlaps_defect" for rel in r["relations"]))
                self.assertFalse(any(rel["rel"] == "clips_bounds_defect" for rel in r["relations"]))
            else:
                inj = r["injected_defect_type"]
                found = {d["defect_type"] for d in r["defects"]}
                self.assertIn(inj, found, msg=f"Missing injected defect {inj} in {r['id']}")
                defects_seen.update(found)

        self.assertEqual(ui_classes_seen, set(mod.CANONICAL_UI_CLASSES))
        self.assertEqual(relations_seen, set(mod.CANONICAL_SPATIAL_RELATIONS))
        self.assertEqual(defects_seen, set(mod.CANONICAL_DEFECT_TYPES))

    def test_rtl_layout_mirrors_horizontal_order(self) -> None:
        arch = mod.CANONICAL_ARCHETYPES[0]
        pal = mod.CANONICAL_PALETTES[0]
        ora = {"ok": True, "stage1_schema_ok": True, "stage2_wcag_ok": True, "stage3_geometry_ok": True, "min_contrast_ratio": 7.5, "viewports_passed": 5, "oracle_backend": "pure_python_parametric_fallback"}
        ltr = mod.synthesize_parametric_ui_layout(arch, pal, mod.CANONICAL_VIEWPORTS[0], ora, 0)
        rtl = mod.synthesize_parametric_ui_layout(arch, pal, mod.CANONICAL_VIEWPORTS[3], ora, 0)

        ltr_chips = [e for e in ltr["elements"] if e["ui_class"] == "filter_chip"]
        rtl_chips = [e for e in rtl["elements"] if e["ui_class"] == "filter_chip"]
        self.assertEqual(len(ltr_chips), 3)
        self.assertEqual(len(rtl_chips), 3)
        # First chip is leftmost in LTR and rightmost in RTL!
        self.assertLess(ltr_chips[0]["bbox_src"][0], ltr_chips[2]["bbox_src"][0])
        self.assertGreater(rtl_chips[0]["bbox_src"][0], rtl_chips[2]["bbox_src"][0])

    def test_all_4_defect_types_on_phone_and_dual_pane(self) -> None:
        arch = mod.CANONICAL_ARCHETYPES[0]
        pal = mod.CANONICAL_PALETTES[0]
        ora = {"ok": True, "stage1_schema_ok": True, "stage2_wcag_ok": True, "stage3_geometry_ok": True, "min_contrast_ratio": 7.5, "viewports_passed": 5, "oracle_backend": "pure_python_parametric_fallback"}
        for vp in (mod.CANONICAL_VIEWPORTS[0], mod.CANONICAL_VIEWPORTS[4]):
            for dtype in mod.CANONICAL_DEFECT_TYPES:
                row = mod.synthesize_parametric_ui_layout(arch, pal, vp, ora, 1, defect_type=dtype)
                found = {d["defect_type"] for d in row["defects"]}
                self.assertIn(dtype, found, msg=f"{dtype} not detected on {vp.name}")


class TestTaintQuarantineLeakageAndTrackA(unittest.TestCase):
    def test_bidi_stripping_and_quarantine_audit_fail_closed(self) -> None:
        dirty = "SAFE\u202eINJECT\u200bTEXT"
        wrapped = mod.wrap_untrusted_vision_ocr(dirty)
        self.assertEqual(wrapped, "<UNTRUSTED_VISION_OCR>SAFEINJECTTEXT</UNTRUSTED_VISION_OCR>")

        valid_rec: Dict[str, Any] = {
            "id": "r1",
            "untrusted_ocr": True,
            "taint_class": mod.TAINT_CLASS,
            "quarantine_tag": mod.QUARANTINE_TAG,
            "cloud_egress_bytes": 0,
            "quarantined_digest": wrapped,
        }
        self.assertEqual(mod.audit_record_for_secrets_and_taint(valid_rec), [])

        bad_taint = dict(valid_rec, untrusted_ocr=False)
        self.assertIn("missing_or_false_untrusted_ocr", mod.audit_record_for_secrets_and_taint(bad_taint))

        bad_egress = dict(valid_rec, cloud_egress_bytes=128)
        self.assertTrue(any("nonzero_cloud_egress" in e for e in mod.audit_record_for_secrets_and_taint(bad_egress)))

        bad_path = dict(valid_rec, note="/Users/alice/secret/file.png")
        self.assertIn("forbidden_pattern:host_home_path", mod.audit_record_for_secrets_and_taint(bad_path))

        bad_bs = dict(valid_rec, note="https://app-automate.browserstack.com/builds/123")
        self.assertIn("forbidden_pattern:browserstack_url", mod.audit_record_for_secrets_and_taint(bad_bs))

    def test_track_a_harvester_and_form_factors_on_temp_fixture(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp) / "bs"
            fixtures = [
                ("ios_real_devices/iphone_17_pro_26_6/screenshots/01_sculptor_initial_v1.png", (380, 824), {"device": "iPhone 17 Pro", "os": "ios", "os_version": "26.6", "status": "passed"}),
                ("wave3_eval/ipad_9th_18_6/screenshots/01_sculptor_initial_v1.png", (768, 1024), {"device": "iPad 9th", "os": "ios", "os_version": "18.6", "status": "passed"}),
                ("wave5_android17_unblock/samsung_galaxy_tab_s12_plus_17_0/screenshots/00_launch_t03s.png", (800, 800), {"device": "Samsung Galaxy Tab S12 Plus", "os": "android", "os_version": "17.0", "status": "passed"}),
                ("extended_fleet/google_pixel_8_14_0/screenshots/rtl_hires/tl_001.png", (800, 800), {"device": "Google Pixel 8", "os": "android", "os_version": "14.0", "status": "passed"}),
            ]
            for rel, (w, h), smeta in fixtures:
                p = root / rel
                p.parent.mkdir(parents=True, exist_ok=True)
                p.write_bytes(_make_minimal_png_bytes(w, h))
                # Place session_detail.json at the device folder level
                dev_dir = root / pathlib.Path(rel).parts[0] / pathlib.Path(rel).parts[1]
                (dev_dir / "session_detail.json").write_text(json.dumps(smeta), encoding="utf-8")

            records, stats = mod.harvest_browserstack_screenshots(root)
            self.assertEqual(len(records), 4)
            self.assertEqual(stats["valid_pngs_harvested"], 4)
            self.assertEqual(stats["invalid_pngs_skipped"], 0)
            self.assertEqual(set(stats["form_factors"].keys()), {"phone", "tablet", "dual_pane"})

            by_slug = {r["device"]["device_slug"]: r for r in records}
            iphone = by_slug["iphone_17_pro_26_6"]
            self.assertTrue(any(m["region_type"] == "dynamic_island" for m in iphone["safe_area_masks"]))
            self.assertEqual(iphone["device"]["form_factor"], "phone")
            self.assertEqual(by_slug["ipad_9th_18_6"]["device"]["form_factor"], "tablet")
            self.assertEqual(by_slug["samsung_galaxy_tab_s12_plus_17_0"]["device"]["form_factor"], "dual_pane")
            self.assertTrue(by_slug["google_pixel_8_14_0"]["capture"]["is_rtl_capture"])
            for r in records:
                self.assertEqual(mod.audit_record_for_secrets_and_taint(r), [])

    def test_zero_benchmark_leakage_detects_collisions_and_clears_clean_rows(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            bdir = pathlib.Path(tmp) / "benchmarks"
            bdir.mkdir()
            (bdir / "sealed_test.jsonl").write_text(
                json.dumps({"id": "bench_001", "user_text": "Exact sealed benchmark prompt text"}) + "\n",
                encoding="utf-8",
            )
            clean_res = mod.audit_zero_benchmark_leakage(
                [{"id": "bridge_001", "user_text": "Completely distinct synthetic training utterance"}],
                bdir,
            )
            self.assertTrue(clean_res["zero_leakage_verified"])

            dirty_id = mod.audit_zero_benchmark_leakage(
                [{"id": "bench_001", "user_text": "Other text"}], bdir
            )
            self.assertFalse(dirty_id["zero_leakage_verified"])
            self.assertEqual(dirty_id["id_collisions"], 1)

            dirty_txt = mod.audit_zero_benchmark_leakage(
                [{"id": "bridge_002", "user_text": "  EXACT sealed  benchmark prompt text "}], bdir
            )
            self.assertFalse(dirty_txt["zero_leakage_verified"])
            self.assertEqual(dirty_txt["text_collisions"], 1)

        # Also verify against the real workspace benchmarks dir if present
        if mod.DEFAULT_BENCHMARKS_DIR.is_dir():
            ids, texts, fcounts = mod.load_sealed_benchmark_fingerprints(mod.DEFAULT_BENCHMARKS_DIR)
            self.assertGreaterEqual(len(fcounts), 8)
            self.assertGreater(len(ids), 400)
            self.assertGreater(len(texts), 200)


class TestCliDeterminismAndBareVenvEndToEnd(unittest.TestCase):
    def test_cli_determinism_and_strict_oracle_flag(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = pathlib.Path(tmp)
            bs_dir = tmp_path / "bs"
            p1 = bs_dir / "ios_real_devices" / "iphone_17_pro_26_6" / "screenshots" / "01_sculptor_initial_v1.png"
            p2 = bs_dir / "extended_fleet" / "google_pixel_8_14_0" / "screenshots" / "01_LiveUiSculptorComposeAuditTest_a.png"
            p1.parent.mkdir(parents=True)
            p2.parent.mkdir(parents=True)
            p1.write_bytes(_make_minimal_png_bytes(380, 824))
            p2.write_bytes(_make_minimal_png_bytes(800, 800))
            (p1.parent.parent / "session_detail.json").write_text(
                json.dumps({"device": "iPhone 17 Pro", "os": "ios", "os_version": "26.6", "status": "passed"}),
                encoding="utf-8",
            )
            (p2.parent.parent / "session_detail.json").write_text(
                json.dumps({"device": "Google Pixel 8", "os": "android", "os_version": "14.0", "status": "passed"}),
                encoding="utf-8",
            )

            out1 = tmp_path / "run1"
            out2 = tmp_path / "run2"
            missing_oracle = tmp_path / "nonexistent_oracle_bin"
            rep_md = tmp_path / "report.md"
            rep_json = tmp_path / "report.json"

            # --strict-rust-oracle must fail closed when binary is missing
            with self.assertRaises(FileNotFoundError):
                mod.main(
                    [
                        "--browserstack-root", str(bs_dir),
                        "--oracle-bin", str(missing_oracle),
                        "--benchmarks-dir", str(mod.DEFAULT_BENCHMARKS_DIR),
                        "--output-dir", str(out1),
                        "--strict-rust-oracle",
                    ]
                )

            # Two consecutive bare-venv fallback runs must produce byte-identical JSONL splits!
            common_args = [
                "--browserstack-root", str(bs_dir),
                "--oracle-bin", str(missing_oracle),
                "--benchmarks-dir", str(mod.DEFAULT_BENCHMARKS_DIR),
                "--archetype-limit", "10",
                "--palette-limit", "2",
                "--defect-negatives-per-type", "5",
                "--bridge-per-track-scale", "0.1",
            ]
            rc1 = mod.main(
                common_args
                + [
                    "--output-dir", str(out1),
                    "--report-md", str(rep_md),
                    "--report-json", str(rep_json),
                ]
            )
            rc2 = mod.main(common_args + ["--output-dir", str(out2)])
            self.assertEqual(rc1, 0)
            self.assertEqual(rc2, 0)

            m1 = json.loads((out1 / "manifest.json").read_text(encoding="utf-8"))
            m2 = json.loads((out2 / "manifest.json").read_text(encoding="utf-8"))
            self.assertEqual(m1["splits"], m2["splits"])
            self.assertEqual(m1["track_b_oracle_summary"]["oracle_backend"], "pure_python_parametric_fallback")
            self.assertTrue(m1["sealed_benchmark_leakage_audit"]["zero_leakage_verified"])
            self.assertEqual(m1["totals"]["canonical_ui_classes_covered"], 14)
            self.assertEqual(m1["totals"]["canonical_spatial_relations_covered"], 8)
            self.assertEqual(m1["totals"]["canonical_defect_types_covered"], 4)
            self.assertEqual(m1["totals"]["canonical_archetypes_covered"], 10)
            self.assertEqual(m1["totals"]["canonical_palettes_covered"], 2)
            self.assertEqual(m1["totals"]["canonical_viewports_covered"], 5)
            self.assertEqual(m1["totals"]["canonical_device_groups_covered"], 12)
            self.assertEqual(m1["splits"]["test_real_devices.jsonl"]["rows"], 1)
            self.assertTrue(rep_md.is_file() and "Mirage-UI" in rep_md.read_text(encoding="utf-8"))
            self.assertTrue(rep_json.is_file() and json.loads(rep_json.read_text(encoding="utf-8"))["totals"]["total_rows"] == 242)


if __name__ == "__main__":
    unittest.main()
