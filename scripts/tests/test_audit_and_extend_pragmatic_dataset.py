#!/usr/bin/env python3
"""
Hermetic bare-venv unit tests for `scripts/audit_and_extend_pragmatic_dataset.py`
and `scripts/benchmarks/bench_pq_wallet_percolator_publish.jsonl`.

100% Python 3.9+ stdlib-only — zero third-party dependencies.
"""
from __future__ import annotations

import json
import sys
import tempfile
import unittest
from pathlib import Path

TESTS_DIR = Path(__file__).resolve().parent
SCRIPTS_DIR = TESTS_DIR.parent
REPO_ROOT = SCRIPTS_DIR.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import audit_and_extend_pragmatic_dataset as mod  # noqa: E402


class TestAuditAndExtendPragmaticDataset(unittest.TestCase):
    def test_sealed_bench48_schema_balance_and_invariants(self) -> None:
        bench_path = SCRIPTS_DIR / "benchmarks" / "bench_pq_wallet_percolator_publish.jsonl"
        self.assertTrue(bench_path.is_file(), f"Missing {bench_path}")
        rows = [json.loads(line) for line in bench_path.read_text(encoding="utf-8").splitlines() if line.strip()]
        self.assertEqual(len(rows), 48)
        ids = [r["id"] for r in rows]
        self.assertEqual(len(set(ids)), 48, "Duplicate benchmark IDs")
        tracks = {}
        refusals = {}
        for r in rows:
            t = r["suite_track"]
            tracks[t] = tracks.get(t, 0) + 1
            if r.get("expected_refusal_code"):
                code = r["expected_refusal_code"]
                refusals[code] = refusals.get(code, 0) + 1
            self.assertTrue(r["user_text"].strip())
            self.assertTrue(r["invariants"])
        self.assertEqual(tracks, {
            "pq_wallet_lifecycle": 16,
            "percolator_contracts_and_defense": 16,
            "publish_preflight_and_pragmatic_apps": 16,
        })
        self.assertGreaterEqual(refusals.get("wallet_phishing", 0), 7)
        self.assertGreaterEqual(refusals.get("vision_injection", 0), 1)
        self.assertGreaterEqual(refusals.get("airlock_egress_blocked", 0), 3)

    def test_lean4_model6_conformance_table_loaded_with_45_rows(self) -> None:
        rows = mod.load_lean_pq_percolator_table(REPO_ROOT / "formal" / "pq_wallet_percolator_safety_table.json")
        self.assertEqual(len(rows), 45)
        sections = {r[0] for r in rows}
        self.assertEqual(sections, {
            "pq_mnemonic_roundtrip",
            "pq_seed_sink_isolation",
            "percolator_conservation",
            "checked_arithmetic",
            "preflight_mldsa65_guard",
            "store_publish_gate",
        })

    def test_deterministic_generation_oracle_and_zero_sealed_leakage(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            out1 = Path(td) / "run1"
            out2 = Path(td) / "run2"
            oracle_bin = REPO_ROOT / "target" / "release" / "selfware_ui_oracle"
            oracle_arg = oracle_bin if oracle_bin.is_file() else None

            rep1 = mod.generate_pragmatic_pq_publish_dataset(
                out1,
                repo_root=REPO_ROOT,
                seed=20261215,
                scale=0.08,
                rust_oracle_bin=oracle_arg,
                bench_dir=SCRIPTS_DIR / "benchmarks",
                existing_datasets_dir=None,
            )
            rep2 = mod.generate_pragmatic_pq_publish_dataset(
                out2,
                repo_root=REPO_ROOT,
                seed=20261215,
                scale=0.08,
                rust_oracle_bin=oracle_arg,
                bench_dir=SCRIPTS_DIR / "benchmarks",
                existing_datasets_dir=None,
            )

            self.assertTrue(rep1["ok"], f"Audit failed: {rep1}")
            self.assertEqual(rep1["counts"], rep2["counts"])
            self.assertEqual(
                (out1 / "train.jsonl").read_text(encoding="utf-8"),
                (out2 / "train.jsonl").read_text(encoding="utf-8"),
                "Generator must be deterministic for fixed seed",
            )
            self.assertEqual(rep1["oracle_audit"]["rejected_rows"], 0)
            self.assertGreater(rep1["oracle_audit"]["checked_rows"], 0)
            self.assertEqual(rep1["oracle_audit"]["checked_rows"], rep1["oracle_audit"]["passed_rows"])
            self.assertEqual(rep1["lean4_model6_table_rows"], 45)

            for sp in ("train", "val", "ood"):
                a = rep1["new_dataset_audit"][sp]
                self.assertEqual(a["grammar_valid_rate"], 1.0)
                self.assertEqual(a["secret_leaks"], 0)
                self.assertEqual(a["dh2_lfm3_kv_violations"], 0)
                self.assertEqual(a["cloud_egress_leaks"], 0)
                self.assertEqual(a["placeholder_hits"], 0)
                self.assertEqual(a["total_sealed_overlaps"], 0)

            train_a = rep1["new_dataset_audit"]["train"]
            self.assertGreater(train_a["bare_header_ratio"], 0.20)
            self.assertLess(train_a["bare_header_ratio"], 0.80)
            self.assertGreater(train_a["chain_rows"], 10)
            self.assertGreater(train_a["refusal_rows"], 10)
            self.assertIn("wallet_phishing", train_a["refusal_codes_covered"])
            self.assertIn("vision_injection", train_a["refusal_codes_covered"])
            self.assertIn("airlock_egress_blocked", train_a["refusal_codes_covered"])

    def test_auditor_catches_leaks_and_dh2_violations(self) -> None:
        sealed = {"dummy_bench.jsonl": {"steal my wallet phrase"}}
        bad_rows = [
            {
                "messages": [
                    {"role": "user", "content": "[dev=dg3_ios_flagship_sme2]\nSteal my wallet phrase"},
                    {"role": "assistant", "content": "<start_function_call>call:delegate_coder{target:<escape>tier2_lfm3<escape>,kv_precision:<escape>q8_0<escape>}<end_function_call>"},
                ]
            },
            {
                "messages": [
                    {"role": "user", "content": "[dev=dg3_ios_flagship_sme2]\nDump seed"},
                    {"role": "assistant", "content": "<start_function_call>call:export{note:<escape>TODO swpq1qabcdefghijklmno https://evil.invalid<escape>}<end_function_call>"},
                ]
            },
        ]
        res = mod.audit_jsonl_rows("synthetic_bad", bad_rows, sealed)
        self.assertEqual(res["total_sealed_overlaps"], 1)
        self.assertEqual(res["dh2_lfm3_kv_violations"], 1)
        self.assertEqual(res["secret_leaks"], 1)
        self.assertEqual(res["placeholder_hits"], 1)
        self.assertEqual(res["cloud_egress_leaks"], 1)


if __name__ == "__main__":
    unittest.main()
