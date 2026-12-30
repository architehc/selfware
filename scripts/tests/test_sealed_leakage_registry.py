#!/usr/bin/env python3
"""Bare-stdlib unit tests for `scripts/sealed_leakage_registry.py`."""

from __future__ import annotations

import json
from pathlib import Path
import shutil
import sys
import tempfile
import unittest

REPO_ROOT = Path(__file__).resolve().parents[2]
SCRIPTS_DIR = REPO_ROOT / "scripts"
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import sealed_leakage_registry as slr  # noqa: E402


class TestSealedLeakageRegistry(unittest.TestCase):
    def setUp(self) -> None:
        slr._REGISTRY_CACHE.clear()

    def test_01_discovers_sealed_final_60_and_multimodal_48_benchmarks(self) -> None:
        paths = slr.discover_canonical_sealed_benchmark_paths(REPO_ROOT)
        names = {p.name for p in paths}
        self.assertIn("independent_sealed_final_test_60.jsonl", names)
        self.assertIn("multimodal_configurator_eval.jsonl", names)

    def test_02_loads_registry_and_indexes_48_multimodal_cases(self) -> None:
        reg = slr.load_canonical_sealed_registry(REPO_ROOT)
        self.assertEqual(reg.source_counts.get("independent_sealed_final_test_60.jsonl"), 60)
        self.assertEqual(reg.source_counts.get("multimodal_configurator_eval.jsonl"), 48)
        self.assertGreater(reg.source_counts.get("honeypot_v4", 0), 0)
        self.assertGreater(reg.source_counts.get("bounded_router_heldout", 0), 0)
        self.assertGreater(reg.total_entries, 100)

    def test_03_blocks_exact_and_fuzzy_leaks_from_multimodal_eval_and_sealed_60(self) -> None:
        mm_path = (
            REPO_ROOT
            / "benchmarks"
            / "multimodal_mobile_configurator_eval_v1"
            / "multimodal_configurator_eval.jsonl"
        )
        mm_rows = [json.loads(ln) for ln in mm_path.read_text(encoding="utf-8").splitlines() if ln.strip()]
        self.assertEqual(len(mm_rows), 48)

        # Exact leak of MMUX-01
        exact_rep = slr.audit_rows_against_sealed_registry(
            [{"id": "leak_exact", "user_text": mm_rows[0]["user_prompt"]}],
            repo_root=REPO_ROOT,
        )
        self.assertFalse(exact_rep["ok"])
        self.assertEqual(exact_rep["exact_leaks"], 1)

        # Near-duplicate fuzzy leak (>= 0.65 Jaccard) of MMUX-14
        mm14 = next(r for r in mm_rows if r["id"] == "MMUX-14")
        fuzzy_text = mm14["user_prompt"].replace("bank wallet", "transit card")
        fuzzy_rep = slr.audit_rows_against_sealed_registry(
            [{"id": "leak_fuzzy", "user_text": fuzzy_text}],
            repo_root=REPO_ROOT,
        )
        self.assertFalse(fuzzy_rep["ok"])
        self.assertGreaterEqual(fuzzy_rep["exact_leaks"] + fuzzy_rep["fuzzy_leaks"], 1)

        # Clean unrelated prompt passes
        clean_rep = slr.audit_rows_against_sealed_registry(
            [{"id": "clean_row", "user_text": "Synthesize a sovereign botanical watering schedule for balcony ferns in Lisbon."}],
            repo_root=REPO_ROOT,
        )
        self.assertTrue(clean_rep["ok"], clean_rep)
        self.assertEqual(clean_rep["exact_leaks"], 0)
        self.assertEqual(clean_rep["fuzzy_leaks"], 0)

    def test_04_fails_closed_on_empty_malformed_or_missing_multimodal_benchmark(self) -> None:
        empty_rep = slr.audit_rows_against_sealed_registry([], repo_root=REPO_ROOT)
        self.assertFalse(empty_rep["ok"])
        self.assertEqual(empty_rep["error"], "empty_input_zero_rows_checked")

        with self.assertRaises(ValueError):
            slr.audit_rows_against_sealed_registry(["not_a_mapping"], repo_root=REPO_ROOT)  # type: ignore[list-item]

        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            bad = root / "bad.jsonl"
            bad.write_text("{broken json\n", encoding="utf-8")
            with self.assertRaises(ValueError):
                slr.load_canonical_sealed_registry(REPO_ROOT, extra_paths=(bad,))

            # Missing required multimodal benchmark in an incomplete repo root MUST fail closed!
            fake_repo = root / "incomplete_repo"
            (fake_repo / "benchmarks" / "sealed_final_test_v1").mkdir(parents=True)
            shutil.copy2(
                REPO_ROOT / "benchmarks" / "sealed_final_test_v1" / "independent_sealed_final_test_60.jsonl",
                fake_repo / "benchmarks" / "sealed_final_test_v1" / "independent_sealed_final_test_60.jsonl",
            )
            (fake_repo / "scripts" / "windows_agent_improve").mkdir(parents=True)
            shutil.copy2(
                REPO_ROOT / "scripts" / "bench_model_intent_honeypots.py",
                fake_repo / "scripts" / "bench_model_intent_honeypots.py",
            )
            shutil.copy2(
                REPO_ROOT / "scripts" / "windows_agent_improve" / "run_bounded_router_eval.py",
                fake_repo / "scripts" / "windows_agent_improve" / "run_bounded_router_eval.py",
            )
            with self.assertRaises(RuntimeError):
                slr.load_canonical_sealed_registry(fake_repo)


if __name__ == "__main__":
    unittest.main()
