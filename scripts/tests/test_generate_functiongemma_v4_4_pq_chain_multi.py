#!/usr/bin/env python3
"""Unit tests for Selfware v4.4 PQ Identity, Chaining, Clarification & Multilingual dataset factory."""
from __future__ import annotations

import sys
import tempfile
import unittest
from pathlib import Path

SCRIPTS_DIR = Path(__file__).resolve().parent.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import generate_functiongemma_v4_4_pq_chain_multi as v44  # noqa: E402


class TestFunctionGemmaV44Dataset(unittest.TestCase):
    def test_generate_and_verify_full_v4_4_dataset_zero_leaks_and_20_tools(self) -> None:
        with tempfile.TemporaryDirectory(prefix="sw_fg_v4_4_test_") as td:
            out_dir = Path(td)
            summary = v44.generate_unified_v4_4_dataset(
                out_dir, seed=20261212, target_per_class=260
            )
            self.assertEqual(summary["device_groups_count"], 10)
            self.assertEqual(summary["tools_count"], 20)
            self.assertGreater(summary["counts"]["train_mlx_balanced"], 10000)
            self.assertGreater(summary["counts"]["ood_v4_4"], 250)

            rep = v44.verify_unified_v4_4_dataset(out_dir)
            self.assertTrue(rep["ok"], f"v4.4 dataset verification errors: {rep['errors_sample']}")
            self.assertEqual(rep["leaks"]["train_ood"], 0)
            self.assertEqual(rep["leaks"]["train_val"], 0)
            self.assertEqual(rep["leaks"]["val_ood"], 0)
            self.assertEqual(rep["leaks"]["bench36_overlap"], 0)
            self.assertEqual(rep["tools_covered"], 20)
            for lang in ("en", "es", "de", "fr", "cs", "ja"):
                self.assertIn(lang, rep["langs_covered"])

    def test_v4_4_wire_header_order_matches_rust(self) -> None:
        row = v44.format_promptless_v4_4(
            group_id="dg9_android_seeker_hsm",
            user_text="Prepare 1 SOL transfer",
            completion="<start_function_call>call:pq_identity_wallet{op:<escape>prepare_transfer<escape>}<end_function_call>",
            active_app="travel_offline_kit",
            active_ws="ws_calc",
            layout_locked=True,
            ux="compact,dark,home,err=0",
            vis="receipt:total=12",
            sys_tag="bat80,therm0,ram4200",
            pref_tag="metric,EUR,dark,lang=cs",
            id_tag="unlocked,hsm=seedv,burn=0,lan=1",
        )
        expected_prefix = (
            "<bos><start_of_turn>user\n"
            "[dev=dg9_android_seeker_hsm|app=travel_offline_kit|lock=1|ws=ws_calc|"
            "ux=compact,dark,home,err=0|vis=receipt:total=12|"
            "sys=bat80,therm0,ram4200|pref=metric,EUR,dark,lang=cs|"
            "id=unlocked,hsm=seedv,burn=0,lan=1] Prepare 1 SOL transfer<end_of_turn>\n"
            "<start_of_turn>model\n"
        )
        self.assertEqual(row["prompt"], expected_prefix)


if __name__ == "__main__":
    unittest.main()
