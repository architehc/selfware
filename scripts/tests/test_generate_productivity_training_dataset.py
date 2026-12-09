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

import generate_productivity_training_dataset as gen  # noqa: E402


class TestGenerateProductivityTrainingDataset(unittest.TestCase):
    def test_generates_full_primitive_coverage_and_strict_ood_isolation(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            out_dir = Path(tmp) / "corpus"
            manifest = gen.generate_dataset(out_dir)

            self.assertEqual(manifest["apps_total"], 20)
            self.assertEqual(len(manifest["top10_productivity_apps"]), 10)
            self.assertEqual(len(manifest["similar_in_dist_apps"]), 5)
            self.assertEqual(len(manifest["strictly_heldout_ood_apps"]), 5)

            cov = manifest["primitive_coverage"]
            self.assertEqual(cov["ui_nodes_count"], 25, f"Missing UI nodes: {cov['ui_nodes']}")
            self.assertEqual(cov["swl_actions_count"], 10, f"Missing SWL actions: {cov['swl_actions']}")
            self.assertEqual(cov["layout_templates_count"], 6)
            self.assertEqual(cov["guardrails_count"], 6)
            self.assertEqual(cov["peripheral_interfaces_count"], 12, f"Missing peripherals: {cov['peripheral_interfaces']}")

            # Verify ZERO OOD app leakage into train or val across BOTH tracks!
            ood = set(manifest["strictly_heldout_ood_apps"])
            for track in ("router", "builder"):
                for split in ("train", "val"):
                    for line in (out_dir / f"{track}_{split}.jsonl").read_text(encoding="utf-8").splitlines():
                        row = json.loads(line)
                        self.assertNotIn(
                            row.get("app_id"),
                            ood,
                            f"OOD leakage: {row.get('app_id')} appeared in {track}_{split}.jsonl",
                        )
                ood_apps_seen = {
                    json.loads(line).get("app_id")
                    for line in (out_dir / f"{track}_test_ood.jsonl").read_text(encoding="utf-8").splitlines()
                }
                self.assertTrue(ood.issubset(ood_apps_seen), f"Expected all 5 OOD apps in {track}_test_ood.jsonl")

            # Verify deterministic SHA-256 repeatability
            with tempfile.TemporaryDirectory() as tmp2:
                out2 = Path(tmp2) / "corpus2"
                m2 = gen.generate_dataset(out2)
                self.assertEqual(manifest["files"], m2["files"])


if __name__ == "__main__":
    unittest.main()
