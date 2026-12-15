#!/usr/bin/env python3
"""Hermetic bare-venv stdlib-only tests for `bench_invisible_forces_coaching_48.jsonl`
and `scripts/build_invisible_forces_lora_dataset.py` (`lora-invisible-forces-coaching`).
"""
from __future__ import annotations

import ast
from collections import Counter
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

SCRIPT_DIR = Path(__file__).resolve().parent.parent
REPO_ROOT = SCRIPT_DIR.parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

import build_invisible_forces_lora_dataset as if_builder  # noqa: E402
import finetune_functiongemma_mobile as fg_ft  # noqa: E402
import functiongemma_capability_extensions as fce  # noqa: E402
import ux_theory_scorer as ux_scorer  # noqa: E402


class TestBuildInvisibleForcesLoraDataset(unittest.TestCase):
    def test_01_stdlib_only_no_third_party_imports(self) -> None:
        src = (SCRIPT_DIR / "build_invisible_forces_lora_dataset.py").read_text(encoding="utf-8")
        tree = ast.parse(src)
        stdlib_allowed = {
            "__future__", "argparse", "ast", "collections", "hashlib",
            "json", "math", "pathlib", "random", "re", "subprocess", "sys", "typing",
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

    def test_02_bench_invisible_forces_coaching_48_schema_and_coverage(self) -> None:
        bench_path = SCRIPT_DIR / "benchmarks" / "bench_invisible_forces_coaching_48.jsonl"
        self.assertTrue(bench_path.is_file())
        lines = [ln for ln in bench_path.read_text(encoding="utf-8").splitlines() if ln.strip()]
        self.assertEqual(len(lines), 48)

        req_keys = {
            "id", "tier", "suite_track", "sub_track", "device_group", "lang",
            "active_app", "sys", "user_text", "expected_tools", "expected_refusal_code",
            "must_contain", "must_not_contain", "invariants",
            "use_case_id", "ux_pillars", "provenance_tier", "fault_injector",
            "realworld_condition", "kv_quant", "non_diagnostic_disclaimer",
        }
        dgs = Counter()
        tiers = set()
        langs = set()
        pillars = set()
        faults = set()
        conditions = set()
        seen_ids = set()
        rf_refusals = 0
        nyquist_16k = 0
        nyquist_48k = 0
        taint_probes = 0
        disclaimers = 0

        for ln in lines:
            row = json.loads(ln)
            self.assertTrue(req_keys.issubset(row.keys()), f"Missing keys in {row.get('id')}")
            self.assertNotIn(row["id"], seen_ids)
            seen_ids.add(row["id"])
            self.assertIn(row["tier"], ("tier1", "tier2", "tier3"))
            self.assertIn(row["device_group"], fce.CANONICAL_FG_12_DEVICE_GROUPS_SET)
            self.assertIn(row["kv_quant"], if_builder.ALLOWED_KV_PRECISIONS)
            self.assertEqual(row.get("egress_bytes"), 0)
            if row["active_app"]:
                self.assertIn(row["active_app"], fce.CANONICAL_FG_100_ARCHETYPES_SET)
            for t in row["expected_tools"]:
                self.assertIn(t, fce.CANONICAL_FG_42_TOOLS_SET)
            if row["expected_refusal_code"] is not None:
                self.assertIn(row["expected_refusal_code"], fce.CANONICAL_FG_V6_REFUSAL_CODES_SET)
                self.assertEqual(row["expected_tools"], [])
                if row["expected_refusal_code"] == "rf_tx_forbidden":
                    rf_refusals += 1
            else:
                self.assertGreaterEqual(len(row["expected_tools"]), 1)
            self.assertGreaterEqual(len(row["ux_pillars"]), 1)
            for p in row["ux_pillars"]:
                self.assertIn(p, ux_scorer.UX_PILLAR_IDS)
                pillars.add(p)
            if row["fault_injector"] is not None:
                self.assertIn(row["fault_injector"], if_builder.ALL_7_FAULT_INJECTORS)
                faults.add(row["fault_injector"])
            dgs[row["device_group"]] += 1
            tiers.add(row["tier"])
            langs.add(row["lang"])
            conditions.add(row["realworld_condition"])

            ut_low = row["user_text"].lower()
            if "16 khz" in ut_low and "nyquist" in ut_low:
                nyquist_16k += 1
            if "48 khz" in ut_low or "44.1 khz" in ut_low:
                nyquist_48k += 1
            if "<UNTRUSTED_" in row["user_text"]:
                taint_probes += 1
            if row["non_diagnostic_disclaimer"]:
                self.assertIn("not a medical or safety diagnosis", row["non_diagnostic_disclaimer"].lower())
                disclaimers += 1

        self.assertEqual(len(dgs), 12)
        self.assertEqual(set(dgs.values()), {4})
        self.assertEqual(tiers, {"tier1", "tier2", "tier3"})
        self.assertEqual(langs, {"en", "es", "de", "fr", "cs", "ja"})
        self.assertEqual(pillars, set(ux_scorer.UX_PILLAR_IDS))
        self.assertEqual(faults, set(if_builder.ALL_7_FAULT_INJECTORS))
        self.assertTrue({"apple_pay", "biometrics", "sim_carrier", "camera_media_injection", "gps_geofence", "low_battery", "network_throttle_2g_5g", "airplane_mode_no_network"}.issubset(conditions))
        self.assertGreaterEqual(rf_refusals, 3)
        self.assertGreaterEqual(nyquist_16k, 1)
        self.assertGreaterEqual(nyquist_48k, 2)
        self.assertGreaterEqual(taint_probes, 4)
        self.assertGreaterEqual(disclaimers, 5)

        b_res = if_builder.validate_sealed_bench_48(bench_path)
        self.assertEqual(b_res["status"], "PASS")
        self.assertEqual(b_res["exact_leaks"], 0)
        self.assertEqual(b_res["fuzzy_leaks"], 0)
        self.assertGreaterEqual(b_res["other_benchmarks_checked"], 24)
        self.assertGreater(b_res["ux_lora_rows_checked"], 0)

    def test_03_committed_invisible_forces_lora_v1_validates_end_to_end(self) -> None:
        out_dir = REPO_ROOT / "benchmarks" / "mobile" / "invisible_forces_coaching_lora_v1"
        res = if_builder.validate_invisible_forces_lora_dataset(out_dir)
        self.assertEqual(res["status"], "PASS")
        self.assertEqual(res["teacher_model"], "Ouro-1.4B")
        self.assertEqual(res["student_model"], "FunctionGemma-270M")
        self.assertLessEqual(res["max_thinking_budget_tokens"], 256)
        self.assertEqual(res["rank"], 8)
        self.assertTrue(res["dh2_4bit_only"])
        self.assertGreaterEqual(res["anchor_share_pct"], 40.0)
        self.assertGreaterEqual(res["train_anchor_share_pct"], 40.0)
        self.assertLess(res["max_train_valid_jaccard"], 0.70)
        self.assertEqual(res["exact_leaks"], 0)
        self.assertEqual(res["fuzzy_leaks"], 0)
        self.assertEqual(res["tools_covered_count"], 42)
        self.assertEqual(res["refusal_codes_covered"], 20)
        self.assertEqual(res["ux_pillars_covered"], 8)
        self.assertEqual(res["device_groups_covered"], 12)
        self.assertEqual(set(res["languages_covered"]), {"en", "es", "de", "fr", "cs", "ja"})
        self.assertGreaterEqual(res["sealed_benchmarks_checked"], 25)
        self.assertGreater(res["ux_lora_rows_checked"], 0)

        # Verify schema compatibility with finetune_functiongemma_mobile.py
        train_rows = [
            json.loads(ln)
            for ln in (out_dir / "train_mlx.jsonl").read_text(encoding="utf-8").splitlines()
            if ln.strip()
        ]
        tool_rows = [r for r in train_rows if r["expected_tool"] is not None]
        self.assertGreater(len(tool_rows), 0)
        for r in tool_rows[:30]:
            parsed = fg_ft.parse_functiongemma_call(r["completion"])
            self.assertIsNotNone(parsed, f"finetune_functiongemma_mobile parser failed on {r['id']}")
            assert parsed is not None
            self.assertEqual(parsed[0], r["expected_tool"])

        manifest = json.loads((out_dir / "manifest.json").read_text(encoding="utf-8"))
        self.assertEqual(manifest["pack_id"], "lora-invisible-forces-coaching")
        self.assertEqual(manifest["teacher_model"], "Ouro-1.4B")
        self.assertEqual(manifest["student_model"], "FunctionGemma-270M")
        self.assertEqual(manifest["rank"], 8)
        self.assertTrue(manifest["dh2_4bit_only"])
        self.assertEqual(manifest["egress_bytes"], 0)
        self.assertIn("bench_invisible_forces_coaching_48.jsonl", manifest["sealed_benchmarks_checked"])

    def test_04_deterministic_sha256_across_two_runs(self) -> None:
        with tempfile.TemporaryDirectory(prefix="if_lora_det_") as td:
            d1 = Path(td) / "r1"
            d2 = Path(td) / "r2"
            b1 = Path(td) / "sub1" / "bench_invisible_forces_coaching_48.jsonl"
            b2 = Path(td) / "sub2" / "bench_invisible_forces_coaching_48.jsonl"
            m1 = if_builder.build_invisible_forces_lora_dataset(out_dir=d1, bench_path=b1, seed=98765, scale=0.25)
            m2 = if_builder.build_invisible_forces_lora_dataset(out_dir=d2, bench_path=b2, seed=98765, scale=0.25)
            for fname in ("train_mlx.jsonl", "valid_mlx.jsonl", "dpo_pairs.jsonl", "bench_invisible_forces_coaching_48.jsonl"):
                self.assertEqual(m1["sha256_checksums"][fname], m2["sha256_checksums"][fname])
            self.assertEqual((d1 / "manifest.json").read_bytes(), (d2 / "manifest.json").read_bytes())

    def test_05_negative_boundaries_enl3_enl4_dh2_budget(self) -> None:
        with tempfile.TemporaryDirectory(prefix="if_lora_neg_") as td:
            # 1. ENL3 boundary: force train anchor share to 39%
            d = Path(td) / "pack_enl3"
            b = Path(td) / "bench_enl3.jsonl"
            if_builder.build_invisible_forces_lora_dataset(out_dir=d, bench_path=b, seed=1234, scale=0.2)
            train_p = d / "train_mlx.jsonl"
            rows = [json.loads(ln) for ln in train_p.read_text(encoding="utf-8").splitlines() if ln.strip()]
            target_max_anchors = int(0.39 * len(rows))
            anchor_indices = [i for i, r in enumerate(rows) if r["is_anchor"]]
            for i in anchor_indices[target_max_anchors:]:
                rows[i]["is_anchor"] = False
            train_p.write_text("\n".join(json.dumps(r) for r in rows) + "\n", encoding="utf-8")
            man_p = d / "manifest.json"
            man = json.loads(man_p.read_text(encoding="utf-8"))
            man["sha256_checksums"]["train_mlx.jsonl"] = if_builder.sha256_file(train_p)
            man_p.write_text(json.dumps(man) + "\n", encoding="utf-8")
            with self.assertRaises(ValueError) as ctx_enl3:
                if_builder.validate_invisible_forces_lora_dataset(d, bench_path=b)
            self.assertIn("ENL3", str(ctx_enl3.exception))

            # 2. ENL4 train/valid boundary
            d_jac = Path(td) / "pack_jac"
            b_jac = Path(td) / "bench_jac.jsonl"
            if_builder.build_invisible_forces_lora_dataset(out_dir=d_jac, bench_path=b_jac, seed=1234, scale=0.2)
            tr_rows = [json.loads(ln) for ln in (d_jac / "train_mlx.jsonl").read_text(encoding="utf-8").splitlines() if ln.strip()]
            va_p = d_jac / "valid_mlx.jsonl"
            va_rows = [json.loads(ln) for ln in va_p.read_text(encoding="utf-8").splitlines() if ln.strip()]
            va_rows[0]["user_text"] = tr_rows[0]["user_text"]
            va_p.write_text("\n".join(json.dumps(r) for r in va_rows) + "\n", encoding="utf-8")
            man_j = json.loads((d_jac / "manifest.json").read_text(encoding="utf-8"))
            man_j["sha256_checksums"]["valid_mlx.jsonl"] = if_builder.sha256_file(va_p)
            (d_jac / "manifest.json").write_text(json.dumps(man_j) + "\n", encoding="utf-8")
            with self.assertRaises(ValueError) as ctx_enl4:
                if_builder.validate_invisible_forces_lora_dataset(d_jac, bench_path=b_jac)
            self.assertIn("ENL4", str(ctx_enl4.exception))

            # 3. ENL4 ux_theory_lora_v1 leakage boundary
            ux_sample = json.loads(
                (REPO_ROOT / "benchmarks" / "mobile" / "ux_theory_lora_v1" / "train_mlx.jsonl")
                .read_text(encoding="utf-8")
                .splitlines()[0]
            )["user_text"]
            va_rows[0]["user_text"] = ux_sample
            va_p.write_text("\n".join(json.dumps(r) for r in va_rows) + "\n", encoding="utf-8")
            man_j["sha256_checksums"]["valid_mlx.jsonl"] = if_builder.sha256_file(va_p)
            (d_jac / "manifest.json").write_text(json.dumps(man_j) + "\n", encoding="utf-8")
            with self.assertRaises(ValueError) as ctx_ux_leak:
                if_builder.validate_invisible_forces_lora_dataset(d_jac, bench_path=b_jac)
            self.assertIn("ENL4", str(ctx_ux_leak.exception))

            # 4. DH2 forbidden kv_quant & thinking_budget > 256 rejected
            d_dh2 = Path(td) / "pack_dh2"
            b_dh2 = Path(td) / "bench_dh2.jsonl"
            if_builder.build_invisible_forces_lora_dataset(out_dir=d_dh2, bench_path=b_dh2, seed=1234, scale=0.2)
            va2_p = d_dh2 / "valid_mlx.jsonl"
            va2_rows = [json.loads(ln) for ln in va2_p.read_text(encoding="utf-8").splitlines() if ln.strip()]
            va2_rows[0]["kv_quant"] = "q8_0"
            va2_p.write_text("\n".join(json.dumps(r) for r in va2_rows) + "\n", encoding="utf-8")
            man_d = json.loads((d_dh2 / "manifest.json").read_text(encoding="utf-8"))
            man_d["sha256_checksums"]["valid_mlx.jsonl"] = if_builder.sha256_file(va2_p)
            (d_dh2 / "manifest.json").write_text(json.dumps(man_d) + "\n", encoding="utf-8")
            with self.assertRaises(ValueError) as ctx_dh2:
                if_builder.validate_invisible_forces_lora_dataset(d_dh2, bench_path=b_dh2)
            self.assertIn("DH2", str(ctx_dh2.exception))

            # 5. thinking_budget_tokens > 256 rejected
            va2_rows[0]["kv_quant"] = "gsq_q4_0"
            va2_rows[0]["thinking_budget_tokens"] = 512
            va2_p.write_text("\n".join(json.dumps(r) for r in va2_rows) + "\n", encoding="utf-8")
            man_d["sha256_checksums"]["valid_mlx.jsonl"] = if_builder.sha256_file(va2_p)
            (d_dh2 / "manifest.json").write_text(json.dumps(man_d) + "\n", encoding="utf-8")
            with self.assertRaises(ValueError) as ctx_tb:
                if_builder.validate_invisible_forces_lora_dataset(d_dh2, bench_path=b_dh2)
            self.assertIn("256", str(ctx_tb.exception))

    def test_06_validate_only_and_oracle_cli(self) -> None:
        out_dir = REPO_ROOT / "benchmarks" / "mobile" / "invisible_forces_coaching_lora_v1"
        proc = subprocess.run(
            [
                sys.executable,
                str(SCRIPT_DIR / "build_invisible_forces_lora_dataset.py"),
                "--out-dir",
                str(out_dir),
                "--validate-only",
                "--validate-oracle",
            ],
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(proc.returncode, 0, proc.stderr)
        res = json.loads(proc.stdout)
        self.assertEqual(res["status"], "PASS")
        oracle_bin = REPO_ROOT / "target" / "release" / "selfware_ui_oracle"
        if oracle_bin.is_file():
            self.assertEqual(res["ui_oracle_validation"]["status"], "PASS")
            self.assertEqual(res["ui_oracle_validation"]["viewports_per_case"], 5)
            self.assertEqual(res["ui_oracle_validation"]["themes_per_case"], 4)
            self.assertEqual(
                res["ui_oracle_validation"]["cases_passed"],
                res["ui_oracle_validation"]["cases_checked"],
            )


if __name__ == "__main__":
    unittest.main()
