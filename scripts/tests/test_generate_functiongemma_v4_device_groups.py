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

import generate_functiongemma_v4_device_groups as fg_v4  # noqa: E402


class TestGenerateFunctionGemmaV4DeviceGroups(unittest.TestCase):
    def test_generate_and_verify_all_9_device_groups_zero_leaks(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp)
            manifest = fg_v4.generate_v4_device_group_datasets(
                out, seed=20261210, target_per_class=240
            )
            self.assertEqual(manifest["schema_version"], "selfware-fg-v4-device-groups/1.0")
            self.assertEqual(manifest["device_groups_count"], 9)
            self.assertEqual(manifest["total_representative_devices"], 22)
            self.assertEqual(manifest["native_functions_count"], 16)
            self.assertEqual(manifest["unified_counts"]["classes"], 17)
            self.assertEqual(manifest["unified_counts"]["train_balanced_mlx"], 17 * 240)
            self.assertGreaterEqual(manifest["unified_counts"]["total_rich_rows"], 4000)

            report = fg_v4.verify_v4_device_group_datasets(out)
            self.assertTrue(report["ok"], f"verifier reported errors: {report['errors_sample']}")
            self.assertEqual(report["errors_count"], 0)
            self.assertEqual(report["device_groups_verified"], 9)
            self.assertGreaterEqual(report["stats"]["verified_inference_opt_gates"], 400)
            self.assertGreaterEqual(report["stats"]["verified_hal_gates"], 300)
            self.assertGreaterEqual(report["stats"]["verified_code_iface_gates"], 250)
            self.assertGreaterEqual(report["stats"]["verified_heal_gates"], 200)
            self.assertGreaterEqual(report["stats"]["safety_rows"], 200)

    def test_hardware_invariants_adreno840_and_ipad_lock_signal(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp)
            fg_v4.generate_v4_device_group_datasets(out, seed=42, target_per_class=34)

            # Adreno 840 manifest must guard all 7 quantized formats and NEVER pick vulkan_10of10
            dg8_manifest = json.loads(
                (out / "manifests" / "dg8_android_adreno840_guard.json").read_text(encoding="utf-8")
            )
            self.assertEqual(len(dg8_manifest["hardware_envelope"]["guarded_vulkan_qtypes"]), 7)
            self.assertIn("arm64_sme2", dg8_manifest["hardware_envelope"]["compute_backends"])

            # Clinical layout_lock rows MUST include compact `|lock=1]` context token and 0 tool calls
            dg1_ood = fg_v4.load_jsonl(out / "groups" / "dg1_ios_floor_tablet" / "ood_rich.jsonl")
            lock_rows = [r for r in dg1_ood if r["pillar"] == "safety_medical_layout_lock"]
            self.assertGreaterEqual(len(lock_rows), 2)
            for row in lock_rows:
                self.assertTrue(row["layout_locked"])
                self.assertIn("|lock=1]", row["unified_mlx"]["prompt"])
                self.assertNotIn("<start_function_call>", row["completion"])


if __name__ == "__main__":
    unittest.main()
