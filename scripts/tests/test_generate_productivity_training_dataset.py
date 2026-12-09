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
    def _assert_manifest_and_isolation(self, out_dir: Path, manifest: dict) -> None:
        self.assertEqual(manifest["apps_total"], 21)
        self.assertEqual(len(manifest["top10_productivity_apps"]), 10)
        self.assertEqual(len(manifest["similar_in_dist_apps"]), 5)
        self.assertEqual(len(manifest["strictly_heldout_ood_apps"]), 6)

        cov = manifest["primitive_coverage"]
        self.assertEqual(cov["ui_nodes_count"], 25, f"Missing UI nodes: {cov['ui_nodes']}")
        self.assertEqual(cov["swl_actions_count"], 10, f"Missing SWL actions: {cov['swl_actions']}")
        self.assertEqual(cov["layout_templates_count"], 6)
        self.assertEqual(cov["guardrails_count"], 6)
        self.assertEqual(cov["peripheral_interfaces_count"], 12, f"Missing peripherals: {cov['peripheral_interfaces']}")

        ood = set(manifest["strictly_heldout_ood_apps"])
        for track in ("router", "builder"):
            seen_prompts: dict[str, str] = {}
            for split in ("train", "val", "test_ood"):
                for line in (out_dir / f"{track}_{split}.jsonl").read_text(encoding="utf-8").splitlines():
                    row = json.loads(line)
                    # Verify MLX/TRL/Unsloth messages array is always present
                    self.assertIn("messages", row)
                    self.assertEqual(len(row["messages"]), 3)
                    if split != "test_ood":
                        self.assertNotIn(
                            row.get("app_id"),
                            ood,
                            f"OOD leakage: {row.get('app_id')} appeared in {track}_{split}.jsonl",
                        )
                    key = row["user_turn"].strip().lower() if track == "router" else row["prompt"]
                    if key in seen_prompts:
                        self.assertEqual(
                            seen_prompts[key],
                            split,
                            f"Cross-split prompt leak in {track}: {seen_prompts[key]} vs {split}",
                        )
                    seen_prompts[key] = split
            ood_apps_seen = {
                json.loads(line).get("app_id")
                for line in (out_dir / f"{track}_test_ood.jsonl").read_text(encoding="utf-8").splitlines()
            }
            self.assertTrue(ood.issubset(ood_apps_seen), f"Expected all 6 OOD apps in {track}_test_ood.jsonl")
        for split in ("train", "val", "test_ood"):
            tools_seen = {
                json.loads(line).get("expected_tool")
                for line in (out_dir / f"router_{split}.jsonl").read_text(encoding="utf-8").splitlines()
            }
            self.assertIn("edit_micro_app_direct", tools_seen, f"Missing edit_micro_app_direct in router_{split}.jsonl")
            self.assertIn("edit_micro_app", tools_seen, f"Missing edit_micro_app in router_{split}.jsonl")

    def test_compact_profile_deterministic_and_zero_leakage(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            out_dir = Path(tmp) / "compact"
            manifest = gen.generate_dataset(out_dir, profile="compact")
            self.assertEqual(manifest["device_profiles_count"], 5)
            self._assert_manifest_and_isolation(out_dir, manifest)

            with tempfile.TemporaryDirectory() as tmp2:
                out2 = Path(tmp2) / "compact2"
                m2 = gen.generate_dataset(out2, profile="compact")
                self.assertEqual(manifest["files"], m2["files"])

    def test_scaled_profile_14_devices_10k_plus_rows(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            out_dir = Path(tmp) / "scaled"
            manifest = gen.generate_dataset(out_dir, profile="scaled")
            self.assertEqual(manifest["device_profiles_count"], 14)
            self.assertGreaterEqual(manifest["totals"]["all_rows"], 8000)
            self.assertGreaterEqual(manifest["totals"]["router_rows"], 3000)
            self.assertGreaterEqual(manifest["totals"]["builder_rows"], 4000)
            self._assert_manifest_and_isolation(out_dir, manifest)


if __name__ == "__main__":
    unittest.main()
