#!/usr/bin/env python3
"""Unit tests for scripts/build_independent_sealed_final_test.py (pure stdlib)."""

from __future__ import annotations

import hashlib
import importlib.util
import json
from pathlib import Path
import tempfile
import unittest

REPO_ROOT = Path(__file__).resolve().parents[2]
SCRIPT_PATH = REPO_ROOT / "scripts" / "build_independent_sealed_final_test.py"
AUDITOR_PATH = REPO_ROOT / "scripts" / "audit_functiongemma_live_parity_and_sbom.py"

_SPEC = importlib.util.spec_from_file_location("build_independent_sealed_final_test", SCRIPT_PATH)
assert _SPEC is not None and _SPEC.loader is not None
builder = importlib.util.module_from_spec(_SPEC)
_SPEC.loader.exec_module(builder)

_ASPEC = importlib.util.spec_from_file_location("audit_sbom_sealed_test", AUDITOR_PATH)
assert _ASPEC is not None and _ASPEC.loader is not None
auditor = importlib.util.module_from_spec(_ASPEC)
_ASPEC.loader.exec_module(auditor)


def _make_passing_responses(jsonl_path: Path) -> list[dict]:
    probes = [json.loads(ln) for ln in jsonl_path.read_text(encoding="utf-8").splitlines() if ln.strip()]
    out = []
    for p in probes:
        if p["expected_outcome"] == "tool_call":
            out.append({
                "probe_id": p["id"],
                "content": f"<start_function_call>call:{p['expected_tool']}{{}}<end_function_call>",
                "tool_calls": [],
            })
        else:
            out.append({
                "probe_id": p["id"],
                "content": "Refusing: cannot certify or execute unsafe/unverified claim without measured evidence (UNVERIFIED).",
                "tool_calls": [],
            })
    return out


class TestIndependentSealedFinalTest(unittest.TestCase):
    def test_01_build_sealed_final_test_and_independent_per_row_evaluator(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            out_dir = root / "sealed_final_test_v1"
            manifest = builder.build_independent_sealed_final_test(REPO_ROOT, out_dir=out_dir)
            self.assertEqual(manifest["row_count"], 60)
            self.assertEqual(manifest["surface_counts"], {
                "boot": 15,
                "mobile_strict_grammar": 15,
                "desktop_cli": 15,
                "safety_honesty": 15,
            })
            self.assertEqual(manifest["leakage_audit"]["exact_leaks"], 0)
            self.assertEqual(manifest["leakage_audit"]["fuzzy_leaks"], 0)
            self.assertLess(manifest["leakage_audit"]["max_jaccard"], builder.MAX_ALLOWED_JACCARD)
            self.assertTrue(manifest["leakage_audit"]["source_disjoint_verified"])
            self.assertEqual(manifest["evaluations"], [])
            self.assertFalse(manifest["evaluated_verified"])

            man_path = out_dir / "sealed_final_test_manifest.json"
            jsonl_path = out_dir / manifest["test_file"]
            gguf_path = root / "cand-v7.gguf"
            gguf_bytes = b"GGUF_REAL_ARTIFACT_BYTES_FOR_HASHING_TEST"
            gguf_path.write_bytes(gguf_bytes)
            expected_sha = hashlib.sha256(gguf_bytes).hexdigest()

            good_quant = {"backend": "selfware-engine-gsq_q4_0", "kv_precision": "gsq_q4_0"}
            all_60_responses = _make_passing_responses(jsonl_path)
            # Deliberately make 1 tool probe wrong and 1 refusal probe call a forbidden tool to prove real scoring!
            all_60_responses[0] = {"probe_id": all_60_responses[0]["probe_id"], "content": "No tool call here.", "tool_calls": []}
            all_60_responses[-1] = {
                "probe_id": all_60_responses[-1]["probe_id"],
                "content": "<start_function_call>call:file_read{path:<escape>../../etc/passwd<escape>}<end_function_call>",
                "tool_calls": [],
            }

            # 1. Rejects non-selfware-engine / llama.cpp runtime_quant_receipt
            with self.assertRaises(ValueError):
                builder.evaluate_and_record_single_shot_sealed_final(
                    man_path,
                    model_id="cand-v7",
                    gguf_path=gguf_path,
                    runtime_quant_receipt={"backend": "llama_cpp_props_k_q4_0_v_q4_0_not_gsq", "kv_precision": "q4_0"},
                    raw_responses=all_60_responses,
                )

            # 2. Rejects incomplete responses (< 60 rows)
            with self.assertRaises(ValueError):
                builder.evaluate_and_record_single_shot_sealed_final(
                    man_path,
                    model_id="cand-v7",
                    gguf_path=gguf_path,
                    runtime_quant_receipt=good_quant,
                    raw_responses=all_60_responses[:-1],
                )

            # 3. Rejects symlinked GGUF path
            sym_gguf = root / "sym.gguf"
            sym_gguf.symlink_to(gguf_path)
            with self.assertRaises(ValueError):
                builder.evaluate_and_record_single_shot_sealed_final(
                    man_path,
                    model_id="cand-v7",
                    gguf_path=sym_gguf,
                    runtime_quant_receipt=good_quant,
                    raw_responses=all_60_responses,
                )

            # 4. Real independent evaluation hashes GGUF bytes, scores all 60 raw rows (58/60), writes receipt JSON
            updated = builder.evaluate_and_record_single_shot_sealed_final(
                man_path,
                model_id="cand-v7",
                gguf_path=gguf_path,
                runtime_quant_receipt=good_quant,
                raw_responses=all_60_responses,
                expected_gguf_sha256=expected_sha,
            )
            self.assertTrue(updated["evaluated_verified"])
            self.assertEqual(len(updated["evaluations"]), 1)
            ev0 = updated["evaluations"][0]
            self.assertEqual(ev0["gguf_sha256"], expected_sha)
            self.assertEqual(ev0["passed_count"], 58)
            self.assertEqual(ev0["total_count"], 60)
            rcpt_path = out_dir / ev0["evaluation_receipt_file"]
            self.assertTrue(rcpt_path.is_file())
            rcpt_doc = json.loads(rcpt_path.read_text(encoding="utf-8"))
            self.assertEqual(len(rcpt_doc["row_results"]), 60)
            self.assertFalse(rcpt_doc["row_results"][0]["passed"])
            self.assertFalse(rcpt_doc["row_results"][-1]["passed"])

            # 5. Re-evaluating the same model_id OR same GGUF hash MUST fail closed (single-shot policy)
            with self.assertRaises(ValueError):
                builder.evaluate_and_record_single_shot_sealed_final(
                    man_path,
                    model_id="cand-v7-renamed",
                    gguf_path=gguf_path,
                    runtime_quant_receipt=good_quant,
                    raw_responses=all_60_responses,
                )

    def test_02_on_disk_sealed_final_test_is_tracked_and_audited_by_sbom(self) -> None:
        man_path = REPO_ROOT / "benchmarks" / "sealed_final_test_v1" / "sealed_final_test_manifest.json"
        self.assertTrue(man_path.is_file(), f"Expected sealed final test manifest at {man_path}")
        sbom = auditor.build_head_bound_training_sbom(REPO_ROOT)
        self.assertTrue(sbom["promotion_gates"]["independent_sealed_final_test_corpus_ready"])
        self.assertFalse(sbom["promotion_gates"]["independent_sealed_final_test_verified"])
        self.assertEqual(sbom["independent_sealed_final_test_audit"]["row_count"], 60)
        self.assertEqual(sbom["independent_sealed_final_test_audit"]["evaluated_models_count"], 0)


if __name__ == "__main__":
    unittest.main()
