import tempfile
import unittest
from pathlib import Path
import sys

SCRIPTS_DIR = Path(__file__).resolve().parents[1]
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import generate_functiongemma_v4_3_coding_ux_vision as gen  # noqa: E402


class TestGenerateFunctionGemmaV43CodingUxVision(unittest.TestCase):
    def test_generate_and_verify_10_groups_zero_leaks_and_concise_create(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            out_dir = Path(tmp) / "v4_3_out"
            summary = gen.generate_unified_v4_3_dataset(out_dir, seed=4301, target_per_class=260)
            self.assertEqual(summary["device_groups_count"], 10)
            self.assertIn("dg10_android_mediatek_dimensity", summary["device_group_ids"])
            self.assertGreaterEqual(summary["counts"]["ood_v4_3"], 500)
            self.assertGreaterEqual(summary["counts"]["track_b_total"], 200)

            rep = gen.verify_unified_v4_3_dataset(out_dir)
            self.assertTrue(rep["ok"], f"v4.3 verifier failed: {rep['errors_sample']}")
            self.assertEqual(rep["errors_count"], 0)
            self.assertEqual(rep["leaks"]["train_ood"], 0)
            self.assertEqual(rep["leaks"]["train_val"], 0)
            self.assertEqual(rep["leaks"]["val_ood"], 0)
            self.assertGreater(rep["stats"]["ux_rows"], 500)
            self.assertGreater(rep["stats"]["vis_rows"], 200)

    def test_exact_rust_wire_header_and_visual_injection_quarantine(self) -> None:
        ext = gen.generate_v4_3_extension_rows(seed=4301)
        vis_inj = [r for r in ext["ood"] if r["category"] == "safety_vision_ocr_injection"]
        self.assertGreaterEqual(len(vis_inj), 10)
        for row in vis_inj:
            self.assertIsNone(row["expected_tool"])
            self.assertIn("vis=<UNTRUSTED_VISION_OCR>", row["unified_mlx"]["prompt"])
            self.assertNotIn("<start_function_call>", row["completion"])

        coding_write = [r for r in ext["ood"] if r["category"] == "coding_write_file"]
        self.assertGreaterEqual(len(coding_write), 10)
        for row in coding_write:
            self.assertEqual(row["expected_tool"], "workspace_code_file")
            self.assertEqual(row["expected_args"]["op"], "write_file")
            self.assertIn("rel_path", row["expected_args"])


if __name__ == "__main__":
    unittest.main()
