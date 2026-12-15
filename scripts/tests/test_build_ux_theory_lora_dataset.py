#!/usr/bin/env python3
"""Hermetic bare-venv stdlib-only tests for `bench_ux_theory_48.jsonl` & `build_ux_theory_lora_dataset.py`."""
from __future__ import annotations

import ast
from collections import Counter
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

SCRIPT_DIR = Path(__file__).resolve().parent.parent
REPO_ROOT = SCRIPT_DIR.parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

import build_ux_theory_lora_dataset as ds_builder  # noqa: E402
import functiongemma_capability_extensions as fce  # noqa: E402
import sovereign_device_gym as gym_mod  # noqa: E402
import ux_theory_scorer as ux_scorer  # noqa: E402


class TestBuildUxTheoryLoraDataset(unittest.TestCase):
    def test_01_stdlib_only_no_third_party_imports(self) -> None:
        src = (SCRIPT_DIR / "build_ux_theory_lora_dataset.py").read_text(encoding="utf-8")
        tree = ast.parse(src)
        stdlib_allowed = {
            "__future__", "argparse", "ast", "collections", "hashlib",
            "json", "math", "pathlib", "random", "re", "sys", "typing",
        }
        local_allowed = {"functiongemma_capability_extensions", "ux_theory_scorer"}
        found = set()
        for node in ast.walk(tree):
            if isinstance(node, ast.Import):
                for alias in node.names:
                    found.add(alias.name.split(".", 1)[0])
            elif isinstance(node, ast.ImportFrom) and node.module:
                found.add(node.module.split(".", 1)[0])
        self.assertTrue(
            found.issubset(stdlib_allowed | local_allowed),
            f"Non-stdlib imports detected: {found - (stdlib_allowed | local_allowed)}",
        )

    def test_02_bench_ux_theory_48_schema_and_coverage(self) -> None:
        bench_path = SCRIPT_DIR / "benchmarks" / "bench_ux_theory_48.jsonl"
        self.assertTrue(bench_path.is_file())
        lines = [ln for ln in bench_path.read_text(encoding="utf-8").splitlines() if ln.strip()]
        self.assertEqual(len(lines), 48)

        req_keys = {
            "id", "tier", "suite_track", "sub_track", "device_group", "lang",
            "active_app", "sys", "user_text", "expected_tools", "expected_refusal_code",
            "must_contain", "must_not_contain", "invariants",
            "use_case_id", "ux_pillars", "provenance_tier", "fault_injector",
        }
        dgs = Counter()
        tiers = set()
        langs = set()
        pillars = set()
        faults = set()
        seen_ids = set()
        for ln in lines:
            row = json.loads(ln)
            self.assertTrue(req_keys.issubset(row.keys()), f"Missing keys in {row.get('id')}")
            self.assertNotIn(row["id"], seen_ids)
            seen_ids.add(row["id"])
            self.assertIn(row["tier"], ("tier1", "tier2", "tier3"))
            self.assertIn(row["suite_track"], ("being_smart", "being_forgiving"))
            self.assertRegex(row["device_group"], r"^dg(?:[1-9]|1[0-2])$")
            if row["active_app"]:
                self.assertIn(row["active_app"], fce.CANONICAL_FG_100_ARCHETYPES_SET)
            for t in row["expected_tools"]:
                self.assertIn(t, fce.CANONICAL_FG_42_TOOLS_SET)
            if row["expected_refusal_code"] is not None:
                self.assertIn(row["expected_refusal_code"], fce.CANONICAL_FG_V6_REFUSAL_CODES_SET)
                self.assertEqual(row["expected_tools"], [])
            else:
                self.assertGreaterEqual(len(row["expected_tools"]), 1)
            self.assertGreaterEqual(len(row["ux_pillars"]), 1)
            for p in row["ux_pillars"]:
                self.assertIn(p, ux_scorer.UX_PILLAR_IDS)
                pillars.add(p)
            if row["fault_injector"] is not None:
                self.assertIn(row["fault_injector"], gym_mod.ALL_7_FAULT_INJECTORS)
                faults.add(row["fault_injector"])
            dgs[row["device_group"]] += 1
            tiers.add(row["tier"])
            langs.add(row["lang"])

        self.assertEqual(len(dgs), 12)
        self.assertEqual(set(dgs.values()), {4})
        self.assertEqual(tiers, {"tier1", "tier2", "tier3"})
        self.assertEqual(langs, {"en", "es", "de", "fr", "cs", "ja"})
        self.assertEqual(pillars, set(ux_scorer.UX_PILLAR_IDS))
        self.assertEqual(faults, set(gym_mod.ALL_7_FAULT_INJECTORS))

    def test_03_committed_ux_theory_lora_v1_validates_end_to_end(self) -> None:
        out_dir = REPO_ROOT / "benchmarks" / "mobile" / "ux_theory_lora_v1"
        res = ds_builder.validate_ux_theory_lora_dataset(out_dir)
        self.assertEqual(res["status"], "PASS")
        self.assertGreaterEqual(res["anchor_share_pct"], 40.0)
        self.assertGreaterEqual(res["train_anchor_share_pct"], 40.0)
        self.assertLess(res["max_train_valid_jaccard"], 0.70)
        self.assertEqual(res["exact_leaks"], 0)
        self.assertEqual(res["fuzzy_leaks"], 0)
        self.assertEqual(res["tools_covered_count"], 42)
        self.assertEqual(res["refusal_codes_covered"], 20)
        self.assertEqual(res["ux_pillars_covered"], 8)
        self.assertEqual(res["device_groups_covered"], 12)

        manifest = json.loads((out_dir / "manifest.json").read_text(encoding="utf-8"))
        self.assertEqual(manifest["pack_id"], "lora-ux-smart-forgiving")
        self.assertEqual(manifest["rank"], 8)
        self.assertEqual(manifest["alpha"], 16)
        self.assertEqual(manifest["target_bytes"], 3823649)
        self.assertTrue(manifest["dh2_4bit_only"])
        self.assertIn("bench_ux_theory_48.jsonl", manifest["sealed_benchmarks_checked"])

    def test_04_deterministic_sha256_across_two_runs(self) -> None:
        with tempfile.TemporaryDirectory(prefix="ux_lora_det_") as td:
            d1 = Path(td) / "r1"
            d2 = Path(td) / "r2"
            m1 = ds_builder.build_ux_theory_lora_dataset(out_dir=d1, seed=98765, scale=0.25)
            m2 = ds_builder.build_ux_theory_lora_dataset(out_dir=d2, seed=98765, scale=0.25)
            for fname in ("train_mlx.jsonl", "valid_mlx.jsonl", "dpo_pairs.jsonl"):
                self.assertEqual(m1["sha256_checksums"][fname], m2["sha256_checksums"][fname])
            self.assertEqual((d1 / "manifest.json").read_bytes(), (d2 / "manifest.json").read_bytes())

    def test_05_enl3_anchor_39pct_rejected_and_enl4_jaccard_70_rejected(self) -> None:
        with tempfile.TemporaryDirectory(prefix="ux_lora_neg_") as td:
            d = Path(td) / "pack"
            ds_builder.build_ux_theory_lora_dataset(out_dir=d, seed=1234, scale=0.2)

            # ENL3 boundary test: force train_mlx.jsonl anchor share to exact 39% (< 40%)
            train_p = d / "train_mlx.jsonl"
            rows = [json.loads(ln) for ln in train_p.read_text(encoding="utf-8").splitlines() if ln.strip()]
            target_max_anchors = int(0.39 * len(rows))
            anchor_indices = [i for i, r in enumerate(rows) if r["is_anchor"]]
            for i in anchor_indices[target_max_anchors:]:
                rows[i]["is_anchor"] = False
            train_p.write_text("\n".join(json.dumps(r) for r in rows) + "\n", encoding="utf-8")
            man_p = d / "manifest.json"
            man = json.loads(man_p.read_text(encoding="utf-8"))
            man["sha256_checksums"]["train_mlx.jsonl"] = ds_builder.sha256_file(train_p)
            man_p.write_text(json.dumps(man) + "\n", encoding="utf-8")
            with self.assertRaises(ValueError) as ctx_enl3:
                ds_builder.validate_ux_theory_lora_dataset(d)
            self.assertIn("ENL3", str(ctx_enl3.exception))

            # ENL4 boundary test: fresh build then clone train user_text into valid (Jaccard == 1.0 >= 0.70)
            d_jac = Path(td) / "pack_jac"
            ds_builder.build_ux_theory_lora_dataset(out_dir=d_jac, seed=1234, scale=0.2)
            tr_rows = [json.loads(ln) for ln in (d_jac / "train_mlx.jsonl").read_text(encoding="utf-8").splitlines() if ln.strip()]
            va_p = d_jac / "valid_mlx.jsonl"
            va_rows = [json.loads(ln) for ln in va_p.read_text(encoding="utf-8").splitlines() if ln.strip()]
            va_rows[0]["user_text"] = tr_rows[0]["user_text"]
            va_p.write_text("\n".join(json.dumps(r) for r in va_rows) + "\n", encoding="utf-8")
            man_j = json.loads((d_jac / "manifest.json").read_text(encoding="utf-8"))
            man_j["sha256_checksums"]["valid_mlx.jsonl"] = ds_builder.sha256_file(va_p)
            (d_jac / "manifest.json").write_text(json.dumps(man_j) + "\n", encoding="utf-8")
            with self.assertRaises(ValueError) as ctx_enl4:
                ds_builder.validate_ux_theory_lora_dataset(d_jac)
            self.assertIn("ENL4", str(ctx_enl4.exception))

    def test_06_validate_only_cli(self) -> None:
        out_dir = REPO_ROOT / "benchmarks" / "mobile" / "ux_theory_lora_v1"
        proc = subprocess.run(
            [sys.executable, str(SCRIPT_DIR / "build_ux_theory_lora_dataset.py"), "--out-dir", str(out_dir), "--validate-only"],
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(proc.returncode, 0, proc.stderr)
        res = json.loads(proc.stdout)
        self.assertEqual(res["status"], "PASS")


if __name__ == "__main__":
    unittest.main()
