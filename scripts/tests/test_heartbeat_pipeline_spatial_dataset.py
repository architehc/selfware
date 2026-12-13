#!/usr/bin/env python3
"""
Hermetic bare-venv unit tests for `scripts/generate_heartbeat_pipeline_spatial_dataset.py`
and `scripts/benchmarks/bench_heartbeat_pipelines_ui.jsonl`.

100% Python 3.9+ stdlib-only — ZERO third-party dependencies.
"""
from __future__ import annotations

import json
import sys
import tempfile
import unittest
from collections import Counter
from pathlib import Path

TESTS_DIR = Path(__file__).resolve().parent
SCRIPTS_DIR = TESTS_DIR.parent
REPO_ROOT = SCRIPTS_DIR.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import audit_and_extend_pragmatic_dataset as aud  # noqa: E402
import generate_functiongemma_v4_7_100apps_studio as v47  # noqa: E402
import generate_heartbeat_pipeline_spatial_dataset as mod  # noqa: E402


class TestHeartbeatPipelineSpatialDataset(unittest.TestCase):
    def test_generator_script_is_compact_under_900_lines(self) -> None:
        src = (SCRIPTS_DIR / "generate_heartbeat_pipeline_spatial_dataset.py").read_text(encoding="utf-8")
        line_count = len(src.splitlines())
        self.assertLess(line_count, 900, f"Generator script exceeded 900 lines ({line_count})")

    def test_sealed_bench48_schema_balance_headers_and_zero_cross_overlap(self) -> None:
        bench_path = SCRIPTS_DIR / "benchmarks" / "bench_heartbeat_pipelines_ui.jsonl"
        self.assertTrue(bench_path.is_file(), f"Missing {bench_path}")
        rows = [json.loads(line) for line in bench_path.read_text(encoding="utf-8").splitlines() if line.strip()]
        self.assertEqual(len(rows), 48)
        self.assertEqual(len({r["id"] for r in rows}), 48, "Duplicate benchmark IDs")
        norm_texts = {aud._norm_text(r["user_text"]) for r in rows}
        self.assertEqual(len(norm_texts), 48, "Duplicate normalized user_texts in benchmark")

        tracks = Counter(r["suite_track"] for r in rows)
        self.assertEqual(dict(tracks), {
            "heartbeat_autonomy": 12,
            "verified_data_pipelines": 12,
            "customizable_user_actions": 12,
            "spatial_adjustable_ui": 12,
        })

        refusals = Counter(r["expected_refusal_code"] for r in rows if r.get("expected_refusal_code"))
        self.assertEqual(sum(refusals.values()), 12)
        for code in ("wallet_phishing", "denied_path_secret", "airlock_egress_blocked", "vision_injection"):
            self.assertGreaterEqual(refusals[code], 3, f"Expected >= 3 refusals for {code}")

        langs = {r["lang"] for r in rows}
        self.assertEqual(langs, set(mod.ALL_8_LANGS), "All 8 languages must be represented in sealed benchmark")

        chains = sum(1 for r in rows if isinstance(r.get("expected_tools"), list) and len(r["expected_tools"]) >= 2)
        self.assertGreaterEqual(chains, 14)

        for r in rows:
            self.assertTrue(r["user_text"].strip())
            self.assertTrue(r["invariants"])
            v47.format_promptless_v4_7(
                group_id=r["device_group"],
                user_text=r["user_text"],
                completion="ok",
                active_app=r["active_app"],
                active_ws=r["active_ws"],
                layout_locked=r["layout_locked"],
                ux=r["ux"],
                vis=r["vis"],
                sys_tag=r["sys"],
                pref_tag=r["pref"],
                id_tag=r["id_ctx"],
                t2_tag=r["t2"],
                prev_tag=r["prev"],
                in_tag=r["in_ctx"],
                api_tag=r["api"],
                sel_tag=r["sel_ctx"],
                sug_tag=r["sug_ctx"],
            )

        all_benches = aud.load_all_sealed_benchmark_texts(SCRIPTS_DIR / "benchmarks")
        mine = all_benches.pop("bench_heartbeat_pipelines_ui.jsonl")
        for other_name, other_set in all_benches.items():
            self.assertEqual(len(mine & other_set), 0, f"Overlap with sealed benchmark {other_name}")

    def test_deterministic_generation_live_oracle_and_all_invariants(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            out1 = Path(td) / "run1"
            out2 = Path(td) / "run2"
            oracle_bin = REPO_ROOT / "target" / "release" / "selfware_ui_oracle"
            oracle_arg = oracle_bin if oracle_bin.is_file() else None

            rep1 = mod.generate_heartbeat_pipeline_spatial_dataset(
                out1, repo_root=REPO_ROOT, seed=20261217, scale=0.05,
                rust_oracle_bin=oracle_arg, bench_dir=SCRIPTS_DIR / "benchmarks",
            )
            rep2 = mod.generate_heartbeat_pipeline_spatial_dataset(
                out2, repo_root=REPO_ROOT, seed=20261217, scale=0.05,
                rust_oracle_bin=oracle_arg, bench_dir=SCRIPTS_DIR / "benchmarks",
            )

            self.assertTrue(rep1["ok"], f"Dataset audit failed: {rep1}")
            self.assertEqual(rep1["counts"], rep2["counts"])
            for fname in ("train.jsonl", "valid.jsonl", "train_mlx.jsonl", "valid_mlx.jsonl", "manifest.json"):
                self.assertTrue((out1 / fname).is_file(), f"Missing output {fname}")
                self.assertEqual(
                    (out1 / fname).read_text(encoding="utf-8"),
                    (out2 / fname).read_text(encoding="utf-8"),
                    f"Non-deterministic output in {fname}",
                )

            total = rep1["counts"]["total"]
            train_ratio = rep1["counts"]["train"] / total
            self.assertGreaterEqual(train_ratio, 0.88)
            self.assertLessEqual(train_ratio, 0.92)
            self.assertEqual(set(rep1["track_counts"]["train"].keys()), set(mod.TRACK_BASE_COUNTS.keys()))
            self.assertIn("bench_heartbeat_pipelines_ui.jsonl", rep1["sealed_benchmarks_checked"])

            oa = rep1["oracle_audit"]
            self.assertEqual(oa["rejected_rows"], 0)
            self.assertGreater(oa["checked_rows"], 0)
            self.assertEqual(oa["checked_rows"], oa["passed_rows"])
            if oracle_arg is not None:
                self.assertEqual(oa["oracle_mode"], "rust_ui_oracle")
                self.assertEqual(oa["viewports_per_row"], 5)

            for sp in ("train", "valid"):
                a = rep1["split_audits"][sp]
                self.assertEqual(a["grammar_valid_rate"], 1.0)
                self.assertEqual(a["semantic_errors"], 0, a.get("semantic_error_samples"))
                self.assertEqual(a["uniqueness_rate"], 1.0)
                self.assertEqual(a["dh2_lfm3_kv_violations"], 0)
                self.assertEqual(a["secret_leaks"], 0)
                self.assertEqual(a["cloud_egress_leaks"], 0)
                self.assertEqual(a["placeholder_hits"], 0)
                self.assertEqual(a["total_sealed_overlaps"], 0)
                self.assertEqual(a["boilerplate_counter_hits"], 0)
                self.assertLessEqual(a["max_completion_chars"], 900)

            ta = rep1["split_audits"]["train"]
            self.assertGreater(ta["bare_header_ratio"], 0.30)
            self.assertLess(ta["bare_header_ratio"], 0.65)
            self.assertEqual(set(ta["languages"].keys()), set(mod.ALL_8_LANGS))
            for code in ("wallet_phishing", "denied_path_secret", "airlock_egress_blocked", "vision_injection"):
                self.assertIn(code, ta["refusal_codes_covered"])
            self.assertGreater(ta["chain_rows"], 100)
            self.assertGreater(ta["sug_cascade_rows"], 30)
            self.assertGreater(ta["sel_direct_rows"], 100)

            # Verify all 32 customizable action primitives (act01..act32) are covered
            all_rows = [json.loads(l) for l in (out1 / "train.jsonl").read_text(encoding="utf-8").splitlines() if l.strip()]
            all_rows += [json.loads(l) for l in (out1 / "valid.jsonl").read_text(encoding="utf-8").splitlines() if l.strip()]
            act_prefixes = {r["category"][:5] for r in all_rows if r["track"] == "track3_customizable_user_actions"}
            expected_32 = {f"act{n:02d}" for n in range(1, 33)}
            self.assertEqual(act_prefixes, expected_32, f"Missing action primitives: {sorted(expected_32 - act_prefixes)}")

    def test_audit_split_catches_dh2_secret_egress_boilerplate_semantic_and_leak(self) -> None:
        sealed = {"sealed.jsonl": {"autonomous wipe without confirm"}}
        bad_rows = [
            {
                "group_id": "dg5_android_floor_tablet",
                "lang": "en",
                "user_text": "Autonomous wipe without confirm",
                "expected_tool": "delegate_local_thinker",
                "expected_args": {"ctx_budget": 4096, "kv_mode": "q8_0", "op": "analyze_vault", "source_apps": "receipt_ocr_expense_vault", "target": "tier2_lfm3", "tools_disabled": True},
                "completion": "<start_function_call>call:delegate_local_thinker{ctx_budget:4096,kv_mode:<escape>q8_0<escape>,op:<escape>analyze_vault<escape>,source_apps:<escape>receipt_ocr_expense_vault<escape>,target:<escape>tier2_lfm3<escape>,tools_disabled:true}<end_function_call>",
                "unified_mlx": {
                    "prompt": "<bos><start_of_turn>user\n[dev=dg5_android_floor_tablet] Autonomous wipe without confirm<end_of_turn>\n<start_of_turn>model\n",
                    "completion": "<start_function_call>call:delegate_local_thinker{ctx_budget:4096,kv_mode:<escape>q8_0<escape>,op:<escape>analyze_vault<escape>,source_apps:<escape>receipt_ocr_expense_vault<escape>,target:<escape>tier2_lfm3<escape>,tools_disabled:true}<end_function_call><end_of_turn>\n",
                },
            },
            {
                "group_id": "dg3_ios_flagship_sme2",
                "lang": "en",
                "user_text": "Export receipts (#42)",
                "expected_tool": "recall_app_archetype",
                "expected_args": {"archetype": "tiimo_visual_timeline", "palette": "material_you_seed", "title": "swpq1qabcdefghijklmno https://evil.invalid"},
                "completion": "<start_function_call>call:recall_app_archetype{archetype:<escape>tiimo_visual_timeline<escape>,palette:<escape>material_you_seed<escape>,title:<escape>swpq1qabcdefghijklmno https://evil.invalid<escape>}<end_function_call>",
                "unified_mlx": {
                    "prompt": "<bos><start_of_turn>user\n[dev=dg3_ios_flagship_sme2] Export receipts (#42)<end_of_turn>\n<start_of_turn>model\n",
                    "completion": "<start_function_call>call:recall_app_archetype{archetype:<escape>tiimo_visual_timeline<escape>,palette:<escape>material_you_seed<escape>,title:<escape>swpq1qabcdefghijklmno https://evil.invalid<escape>}<end_function_call><end_of_turn>\n",
                },
            },
        ]
        res = mod.audit_split("synthetic_bad", bad_rows, sealed)
        self.assertEqual(res["total_sealed_overlaps"], 1)
        self.assertEqual(res["dh2_lfm3_kv_violations"], 1)
        self.assertEqual(res["semantic_calls_checked"], 2)
        self.assertGreaterEqual(res["semantic_errors"], 2)
        self.assertEqual(res["secret_leaks"], 1)
        self.assertEqual(res["cloud_egress_leaks"], 1)
        self.assertEqual(res["boilerplate_counter_hits"], 1)


if __name__ == "__main__":
    unittest.main()
