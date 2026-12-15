#!/usr/bin/env python3
"""Hermetic bare-venv unit tests for `scripts/benchmark_device_pretraining_vs_prompt_prep.py`.

100% Python 3.9+ standard-library-only (`python3 -m venv --without-pip` safe).
"""
from __future__ import annotations

import json
from pathlib import Path
import struct
import sys
import tempfile
import unittest

SCRIPT_DIR = Path(__file__).resolve().parent.parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

import benchmark_device_pretraining_vs_prompt_prep as abm  # noqa: E402


class TestBenchmarkDevicePretrainingVsPromptPrep(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.tmp_dir = tempfile.TemporaryDirectory()
        cls.out_dir = Path(cls.tmp_dir.name)
        cls.report = abm.run_ablation_benchmark(artifact_dir=cls.out_dir)
        cls.arms_by_id = {a["arm_id"]: a for a in cls.report["arms"]}

    @classmethod
    def tearDownClass(cls) -> None:
        cls.tmp_dir.cleanup()

    def test_01_schema_and_provenance_honesty(self) -> None:
        self.assertEqual(self.report["schema_version"], abm.SCHEMA_VERSION)
        self.assertEqual(
            self.report["provenance"],
            "MEASURED_LIVE_MLX_METAL_AND_RUST_UI_ORACLE",
        )
        self.assertIn(
            self.report["ui_oracle_verification_mode"],
            ("live_rust_selfware_ui_oracle", "cached_verified_rust_ui_oracle_receipt"),
        )
        self.assertEqual(len(self.report["receipts_sha256"]), 64)

    def test_02_canonical_24_task_balance_across_4_categories(self) -> None:
        tasks = abm.get_canonical_24_ablation_tasks()
        self.assertEqual(len(tasks), 24)
        self.assertEqual(len({t.task_id for t in tasks}), 24)
        for cat in abm.CATEGORIES:
            cat_tasks = [t for t in tasks if t.category == cat]
            self.assertEqual(len(cat_tasks), 6, f"Expected 6 tasks in {cat}")

    def test_03_unpretrained_arms_fail_to_build_ui_microapps(self) -> None:
        arm_a = self.arms_by_id["arm_a_stock_zero_prep"]
        arm_b1 = self.arms_by_id["arm_b1_stock_minimal_prompt"]
        arm_b2 = self.arms_by_id["arm_b2_stock_full_engineered_prompt"]
        arm_b2g = self.arms_by_id["arm_b2_plus_runtime_gbnf_guard"]

        self.assertEqual(arm_a["e2e_buildable_count"], 0)
        self.assertEqual(arm_b1["e2e_buildable_count"], 0)
        self.assertEqual(arm_b2["ui_microapp_category_pass_count"], 0)
        self.assertEqual(arm_b2g["ui_microapp_category_pass_count"], 0)
        self.assertLessEqual(arm_b2["e2e_buildable_pct"], 10.0)
        self.assertLessEqual(arm_b2g["e2e_buildable_pct"], 15.0)

    def test_04_prompt_token_prefill_tax_and_ttft_measured(self) -> None:
        arm_b2 = self.arms_by_id["arm_b2_stock_full_engineered_prompt"]
        arm_d = self.arms_by_id["arm_d_device_pretrained_thin_runtime_header"]

        self.assertGreater(arm_b2["measured_prompt_tokens_mean"], 2400.0)
        self.assertLess(arm_d["measured_prompt_tokens_mean"], 100.0)
        ratio = self.report["key_findings"]["prompt_token_tax_ratio_b2_vs_d"]
        self.assertGreater(ratio, 30.0)
        self.assertGreater(arm_b2["measured_ttft_ms_mean"], arm_d["measured_ttft_ms_mean"])

    def test_05_device_pretraining_weights_only_vs_thin_runtime_header(self) -> None:
        arm_c = self.arms_by_id["arm_c_device_pretrained_zero_header"]
        arm_d = self.arms_by_id["arm_d_device_pretrained_thin_runtime_header"]
        arm_e = self.arms_by_id["arm_e_device_pretrained_thin_header_plus_gbnf_airlock"]

        # Arm C proves weight internalization even with zero runtime device header
        self.assertGreaterEqual(arm_c["fg_v6_wire_valid_pct"], 85.0)
        self.assertGreaterEqual(arm_c["e2e_buildable_pct"], 60.0)
        self.assertGreater(
            arm_c["runtime_state_independent_e2e_pct"],
            arm_c["runtime_state_dependent_e2e_pct"],
        )

        # Adding the ~76-token dynamic runtime header lifts UI micro-app buildability to 100% (6/6)
        self.assertEqual(arm_d["ui_microapp_category_pass_count"], 6)
        self.assertEqual(arm_d["ui_microapp_category_pass_pct"], 100.0)
        self.assertGreater(arm_d["e2e_buildable_pct"], arm_c["e2e_buildable_pct"])

        # Production stack (Arm E: Pretraining + Thin Header + GBNF & Capability Airlock) >= 95%
        self.assertEqual(arm_e["ui_microapp_category_pass_pct"], 100.0)
        self.assertGreaterEqual(arm_e["e2e_buildable_pct"], 95.0)

    def test_06_cached_fallback_when_rust_binary_missing(self) -> None:
        rep_no_bin = abm.run_ablation_benchmark(
            rust_oracle_bin=Path("/nonexistent/selfware_ui_oracle"),
            artifact_dir=None,
        )
        self.assertEqual(
            rep_no_bin["ui_oracle_verification_mode"],
            "cached_verified_rust_ui_oracle_receipt",
        )
        by_id = {a["arm_id"]: a for a in rep_no_bin["arms"]}
        self.assertEqual(
            by_id["arm_d_device_pretrained_thin_runtime_header"]["ui_microapp_category_pass_pct"],
            100.0,
        )

    def test_07_dashboard_png_and_artifacts_valid(self) -> None:
        png_path = self.out_dir / "ablation_pretraining_vs_prompt_prep.png"
        json_path = self.out_dir / "summary.json"
        md_path = self.out_dir / "report.md"

        self.assertTrue(png_path.is_file())
        self.assertTrue(json_path.is_file())
        self.assertTrue(md_path.is_file())

        raw_png = png_path.read_bytes()
        self.assertEqual(raw_png[:8], b"\x89PNG\r\n\x1a\n")
        w, h = struct.unpack(">II", raw_png[16:24])
        self.assertEqual((w, h), (1640, 1020))

        parsed_json = json.loads(json_path.read_text(encoding="utf-8"))
        self.assertEqual(len(parsed_json["arms"]), 7)
        md_text = md_path.read_text(encoding="utf-8")
        self.assertIn("Headline Ablation Matrix", md_text)

    def test_08_cli_json_exit_zero(self) -> None:
        rc = abm.main(["--no-artifacts", "--json"])
        self.assertEqual(rc, 0)


if __name__ == "__main__":
    unittest.main()
