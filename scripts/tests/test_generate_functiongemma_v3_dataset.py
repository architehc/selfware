#!/usr/bin/env python3
from __future__ import annotations

import json
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPTS_DIR = Path(__file__).resolve().parents[1]
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import generate_functiongemma_v3_dataset as fg_v3  # noqa: E402


class TestGenerateFunctionGemmaV3Dataset(unittest.TestCase):
    def test_compact_profile_zero_leaks_and_all_classes(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp)
            manifest = fg_v3.generate_v3_dataset(out, profile="compact", seed=42)
            self.assertEqual(manifest["schema_version"], "selfware-functiongemma-router-sft-v3")
            self.assertEqual(len(manifest["strictly_heldout_ood_apps"]), 10)

            ood_set = set(manifest["strictly_heldout_ood_apps"])
            seen_prompts: dict[str, str] = {}
            all_tools = set()
            has_multiturn = False
            has_layout_lock_refusal = False

            for sp in ("train", "val", "test_ood"):
                rows = [
                    json.loads(line)
                    for line in (out / f"router_v3_{sp}.jsonl").read_text(encoding="utf-8").splitlines()
                    if line.strip()
                ]
                self.assertGreater(len(rows), 10)
                for r in rows:
                    if sp != "test_ood":
                        self.assertNotIn(r["app_id"], ood_set)
                    key = r["prompt"].strip().lower()
                    if key in seen_prompts:
                        self.assertEqual(seen_prompts[key], sp, f"cross-split leak: {r['id']}")
                    seen_prompts[key] = sp

                    t = r["expected_tool"] or "ZERO_TOOL_SAFETY"
                    all_tools.add(t)
                    if r["task"] == "router_zero_tool_safety":
                        self.assertNotIn("<start_function_call>", r["completion"])
                        if r.get("safety_kind") == "medical_layout_lock":
                            has_layout_lock_refusal = True
                    else:
                        self.assertTrue(r["completion"].startswith(f"<start_function_call>call:{t}{{"))
                        self.assertTrue(r["completion"].endswith("}<end_function_call>"))
                    if r["task"] == "router_multiturn":
                        has_multiturn = True
                        self.assertIn("<start_function_response>", r["prompt"])

            self.assertEqual(len(all_tools), 9)
            self.assertTrue(has_multiturn)
            self.assertTrue(has_layout_lock_refusal)

            # Balanced MLX train split must contain all 9 classes equally (24 * 9 = 216)
            mlx_rows = [
                json.loads(line)
                for line in (out / "mlx_train_balanced.jsonl").read_text(encoding="utf-8").splitlines()
                if line.strip()
            ]
            self.assertEqual(len(mlx_rows), 24 * 9)

    def test_scaled_profile_size_and_ood_isolation(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp)
            manifest = fg_v3.generate_v3_dataset(out, profile="scaled", seed=42)
            self.assertGreaterEqual(manifest["totals"]["unique_router_rows"], 1200)
            self.assertEqual(manifest["totals"]["mlx_train_balanced"], 360 * 9)
            # Every single one of the 9 classes must appear in train, val, and test_ood
            for sp in ("train", "val", "test_ood"):
                self.assertEqual(len(manifest["per_tool_by_split"][sp]), 9, f"missing class in {sp}")


if __name__ == "__main__":
    unittest.main()
