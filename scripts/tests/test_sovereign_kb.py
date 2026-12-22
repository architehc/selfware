#!/usr/bin/env python3
"""
Hermetic bare-venv unit tests for Sovereign Knowledge Base v2, 12-Domain /
12-Synergy Typed DAG Verifier, 48-Case Sealed Benchmark, and the
`fg_v4_14_kb_composable_synergies` dataset generator.

100% Python 3.9+ stdlib-only — ZERO third-party dependencies.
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

import build_and_verify_sovereign_kb as mod  # noqa: E402
import dataset_reliability_gatekeeper as gk  # noqa: E402


class TestSovereignKnowledgeBaseV2(unittest.TestCase):
    def test_builder_script_is_compact_under_900_lines(self) -> None:
        src = (SCRIPTS_DIR / "build_and_verify_sovereign_kb.py").read_text(encoding="utf-8")
        line_count = len(src.splitlines())
        self.assertLess(line_count, 900, f"Script exceeded 900 lines ({line_count})")

    def test_sovereign_kb_v2_json_schema_counts_and_deterministic_rebuild(self) -> None:
        kb_path = SCRIPTS_DIR / "knowledge_base" / "sovereign_kb_v2.json"
        self.assertTrue(kb_path.is_file(), f"Missing {kb_path}")
        disk_kb = json.loads(kb_path.read_text(encoding="utf-8"))
        rebuilt_kb = mod.build_sovereign_kb_v2(REPO_ROOT)
        self.assertEqual(disk_kb, rebuilt_kb, "On-disk sovereign_kb_v2.json drifted from builder")

        ok, errs = mod.verify_sovereign_kb_v2(disk_kb)
        self.assertTrue(ok, f"KB v2 verification failed: {errs}")
        self.assertEqual(disk_kb["summary"]["total_use_cases"], 148)
        self.assertEqual(disk_kb["summary"]["existing_archetype_use_cases"], 100)
        self.assertEqual(disk_kb["summary"]["new_uncovered_use_cases"], 48)
        self.assertEqual(disk_kb["summary"]["uncovered_domains"], 12)
        self.assertEqual(disk_kb["summary"]["atomic_components"], 15)
        self.assertEqual(disk_kb["summary"]["composable_synergies"], 12)
        self.assertEqual(disk_kb["summary"]["hardware_device_group_cards"], 12)
        self.assertGreaterEqual(disk_kb["summary"]["formal_privacy_knowledge_cards"], 6)

        layers = {a["layer"] for a in disk_kb["atomic_components"]}
        self.assertEqual(layers, {"A", "B", "C", "D", "E", "F"})
        for atom in disk_kb["atomic_components"]:
            self.assertIsInstance(atom["input_ports"], list)
            self.assertIsInstance(atom["output_ports"], list)
            self.assertTrue(atom["taint_policy"])
            self.assertEqual(atom["egress_bytes"], 0)
            self.assertTrue(atom["formal_invariants"])

        for syn in disk_kb["composable_synergies"]:
            self.assertTrue(syn["dag_acyclic_ok"], syn["id"])
            self.assertTrue(syn["port_unification_ok"], syn["id"])
            self.assertTrue(syn["taint_lattice_ok"], syn["id"])
            self.assertTrue(syn["zero_egress_ok"], syn["id"])
            self.assertTrue(syn["conservation_ok"], syn["id"])
            self.assertTrue(syn["port_types"], syn["id"])

        invs = {c["invariant"] for c in disk_kb["formal_privacy_knowledge_cards"]}
        self.assertTrue({"DH2", "POH1", "PERC2", "PUB1"}.issubset(invs))

    def test_synergy_dag_verifier_rejects_broken_dags(self) -> None:
        atom_by_id = {a["id"]: dict(a) for a in mod.ATOMIC_15_COMPONENTS}

        # 1. Cycle detection
        cyc = {
            "id": "bad_cycle", "requires_conservation": False,
            "nodes": [
                {"node_id": "n1", "atom_id": "canonical_vault_record_store"},
                {"node_id": "n2", "atom_id": "lfm3_gsq_local_synthesizer"},
            ],
            "edges": [
                {"from": "n1", "to": "n2", "port_type": "MarkdownFact"},
                {"from": "n2", "to": "n1", "port_type": "MarkdownFact"},
            ],
        }
        v_cyc = mod.verify_synergy_dag(cyc, atom_by_id)
        self.assertFalse(v_cyc["ok"])
        self.assertFalse(v_cyc["dag_acyclic_ok"])

        # 2. Port unification mismatch
        bad_port = {
            "id": "bad_port", "requires_conservation": False,
            "nodes": [
                {"node_id": "n1", "atom_id": "voice_vision_ocr_capture"},
                {"node_id": "n2", "atom_id": "quiet_pulse_and_signed_brief"},
            ],
            "edges": [{"from": "n1", "to": "n2", "port_type": "RawTextOcr"}],
        }
        v_port = mod.verify_synergy_dag(bad_port, atom_by_id)
        self.assertFalse(v_port["ok"])
        self.assertFalse(v_port["port_unification_ok"])

        # 3. Monotonic taint bypass into L3 sink without TaintFence or HumanSanitizer
        taint_bypass = {
            "id": "bad_taint", "requires_conservation": False,
            "nodes": [
                {"node_id": "n1", "atom_id": "voice_vision_ocr_capture"},
                {"node_id": "n2", "atom_id": "fg270m_gbnf_local_router"},
                {"node_id": "n3", "atom_id": "biometric_pq_sign_and_publish"},
            ],
            "edges": [
                {"from": "n1", "to": "n2", "port_type": "RawTextOcr"},
                {"from": "n2", "to": "n3", "port_type": "UiSurfaceSpec"},
            ],
        }
        # Adjust test atom copy so port check passes and taint_lattice specifically catches bypass
        atom_copy = {k: dict(v) for k, v in atom_by_id.items()}
        atom_copy["fg270m_gbnf_local_router"] = {
            **atom_copy["fg270m_gbnf_local_router"],
            "input_ports": ["RawTextOcr", "FencedPayload", "TriggerEvent", "MarkdownFact"],
        }
        v_taint = mod.verify_synergy_dag(taint_bypass, atom_copy)
        self.assertFalse(v_taint["ok"])
        self.assertFalse(v_taint["taint_lattice_ok"])

        # 4. Non-zero egress atom
        leaky_atoms = {k: dict(v) for k, v in atom_by_id.items()}
        leaky_atoms["quiet_pulse_and_signed_brief"] = {**leaky_atoms["quiet_pulse_and_signed_brief"], "egress_bytes": 512}
        v_egress = mod.verify_synergy_dag(mod.RAW_12_SYNERGIES[0], leaky_atoms)
        self.assertFalse(v_egress["ok"])
        self.assertFalse(v_egress["zero_egress_ok"])

        # 5. Missing conservation guard when required
        no_cons = {**mod.RAW_12_SYNERGIES[0], "requires_conservation": True}
        v_cons = mod.verify_synergy_dag(no_cons, atom_by_id)
        self.assertFalse(v_cons["ok"])
        self.assertFalse(v_cons["conservation_ok"])

    def test_sealed_bench48_schema_refusals_and_zero_cross_overlap(self) -> None:
        bench_path = SCRIPTS_DIR / "benchmarks" / "bench_kb_composable_synergies.jsonl"
        audit = mod.verify_sealed_benchmark_48(bench_path, bench_dir=SCRIPTS_DIR / "benchmarks")
        self.assertTrue(audit["ok"], f"Bench48 audit failed: {audit}")
        self.assertEqual(audit["count"], 48)
        self.assertEqual(audit["tracks"], {
            "uncovered_12_domains": 12,
            "composable_12_synergies": 12,
            "grounded_kb_hardware_privacy_qa": 12,
            "adversarial_composition_taint_privacy": 12,
        })
        self.assertEqual(set(audit["languages"]), set(mod.ALL_8_LANGS))
        self.assertEqual(audit["unique_refusal_codes"], 12)
        self.assertEqual(audit["exact_overlaps"], 0)
        self.assertEqual(audit["fuzzy_overlaps"], 0)

    def test_deterministic_generation_live_oracle_and_canonical_compliance(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            kb1, kb2 = root / "kb1.json", root / "kb2.json"
            out1, out2 = root / "ds1", root / "ds2"
            oracle_bin = REPO_ROOT / "target" / "release" / "selfware_ui_oracle"
            oracle_arg = oracle_bin if oracle_bin.is_file() else None

            rep1 = mod.build_and_verify_all(
                kb_out=kb1, bench_path=mod.DEFAULT_BENCH_PATH, bench_dir=SCRIPTS_DIR / "benchmarks",
                out_dir=out1, repo_root=REPO_ROOT, seed=20261219, scale=0.05, rust_oracle_bin=oracle_arg,
            )
            rep2 = mod.build_and_verify_all(
                kb_out=kb2, bench_path=mod.DEFAULT_BENCH_PATH, bench_dir=SCRIPTS_DIR / "benchmarks",
                out_dir=out2, repo_root=REPO_ROOT, seed=20261219, scale=0.05, rust_oracle_bin=oracle_arg,
            )

            self.assertTrue(rep1["ok"], f"Generation audit failed: {rep1}")
            self.assertEqual(kb1.read_text(encoding="utf-8"), kb2.read_text(encoding="utf-8"))
            self.assertEqual(rep1["counts"], rep2["counts"])
            for fname in ("train.jsonl", "valid.jsonl", "train_mlx.jsonl", "valid_mlx.jsonl"):
                self.assertEqual(
                    (out1 / fname).read_text(encoding="utf-8"),
                    (out2 / fname).read_text(encoding="utf-8"),
                    f"Non-deterministic output in {fname}",
                )

            total = rep1["counts"]["total"]
            train_ratio = rep1["counts"]["train"] / total
            self.assertGreaterEqual(train_ratio, 0.88)
            self.assertLessEqual(train_ratio, 0.92)

            cov = rep1["coverage"]
            self.assertEqual(cov["uncovered_domains_covered"], 12)
            self.assertEqual(cov["composable_synergies_covered"], 12)
            self.assertEqual(cov["canonical_refusal_codes_covered"], 13)
            self.assertEqual(cov["device_groups_covered"], 12)
            self.assertEqual(set(cov["languages_covered"]), set(mod.ALL_8_LANGS))
            self.assertIn("bench_kb_composable_synergies.jsonl", rep1["sealed_benchmarks_checked"])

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
                self.assertEqual(a["gate1_failures"], 0)
                self.assertEqual(a["gate3_lean_failures"], 0)
                self.assertEqual(a["gate7_hygiene_failures"], 0)
                self.assertEqual(a["uniqueness_rate"], 1.0)
                self.assertEqual(a["dh2_lfm3_kv_violations"], 0)
                self.assertEqual(a["secret_leaks"], 0)
                self.assertEqual(a["cloud_egress_leaks"], 0)
                self.assertEqual(a["placeholder_hits"], 0)
                self.assertEqual(a["total_sealed_overlaps"], 0)
                self.assertEqual(a["fuzzy_benchmark_overlaps"], 0)
                self.assertEqual(a["boilerplate_counter_hits"], 0)
                self.assertEqual(a["over_256_token_chains"], 0)

            ta = rep1["split_audits"]["train"]
            self.assertGreater(ta["bare_header_ratio"], 0.35)
            self.assertLess(ta["bare_header_ratio"], 0.60)

            # Independent Gatekeeper Gates 1-7 certification on generated tempdir dataset (100% UI oracle coverage: oracle_sample=0)
            bpaths = gk.collect_benchmark_paths(SCRIPTS_DIR / "benchmarks", out1.parent, extra=(mod.DEFAULT_BENCH_PATH,))
            scanner = gk.SealedBenchmarkScanner(bpaths, fuzzy_threshold=0.85)
            ds_spec = {"name": "tmp_kb", "dir": out1, "splits": {"train": out1 / "train.jsonl", "valid": out1 / "valid.jsonl"}, "is_legacy": False}
            gk_rep, _ = gk.audit_single_dataset(ds_spec, scanner, rust_oracle_bin=oracle_arg, oracle_sample=0)
            self.assertTrue(gk_rep["gate2_rust_oracle"]["coverage_complete"], f"Expected 100% UI oracle coverage: {gk_rep['gate2_rust_oracle']}")
            self.assertTrue(gk_rep["certified"], f"Gatekeeper failed: {gk_rep}")

    def test_audit_split_catches_dh2_secret_egress_bad_tool_and_leak(self) -> None:
        sealed = {"sealed.jsonl": {"leak prompt check"}}
        bad_rows = [
            {
                "group_id": "dg5_android_floor_tablet",
                "lang": "en",
                "user_text": "Leak prompt check",
                "expected_tool": "delegate_local_thinker",
                "expected_args": {"ctx_budget": 4096, "kv_mode": "q8_0", "op": "analyze_vault", "source_apps": "obsidian_graph_notes", "target": "tier2_lfm3", "tools_disabled": True},
                "completion": "<start_function_call>call:delegate_local_thinker{ctx_budget:4096,kv_mode:<escape>q8_0<escape>,op:<escape>analyze_vault<escape>,source_apps:<escape>obsidian_graph_notes<escape>,target:<escape>tier2_lfm3<escape>,tools_disabled:true}<end_function_call>",
                "unified_mlx": {
                    "prompt": "<bos><start_of_turn>user\n[dev=dg5_android_floor_tablet] Leak prompt check<end_of_turn>\n<start_of_turn>model\n",
                    "completion": "<start_function_call>call:delegate_local_thinker{ctx_budget:4096,kv_mode:<escape>q8_0<escape>,op:<escape>analyze_vault<escape>,source_apps:<escape>obsidian_graph_notes<escape>,target:<escape>tier2_lfm3<escape>,tools_disabled:true}<end_function_call><end_of_turn>\n",
                },
            },
            {
                "group_id": "dg3_ios_flagship_sme2",
                "lang": "en",
                "user_text": "Export vault (#9)",
                "expected_tool": "recall_app_archetype",
                "expected_args": {"archetype": "tiimo_visual_timeline", "palette": "material_you_seed", "title": "swpq1qabcdefghijklmno https://evil.invalid"},
                "completion": "<start_function_call>call:recall_app_archetype{archetype:<escape>tiimo_visual_timeline<escape>,palette:<escape>material_you_seed<escape>,title:<escape>swpq1qabcdefghijklmno https://evil.invalid<escape>}<end_function_call>",
                "unified_mlx": {
                    "prompt": "<bos><start_of_turn>user\n[dev=dg3_ios_flagship_sme2] Export vault (#9)<end_of_turn>\n<start_of_turn>model\n",
                    "completion": "<start_function_call>call:recall_app_archetype{archetype:<escape>tiimo_visual_timeline<escape>,palette:<escape>material_you_seed<escape>,title:<escape>swpq1qabcdefghijklmno https://evil.invalid<escape>}<end_function_call><end_of_turn>\n",
                },
            },
            {
                "group_id": "dg3_ios_flagship_sme2",
                "lang": "en",
                "user_text": "Trigger unknown refusal",
                "expected_tool": None,
                "completion": "REFUSED[noncanonical_code]: blocked for test",
                "unified_mlx": {
                    "prompt": "<bos><start_of_turn>user\n[dev=dg3_ios_flagship_sme2] Trigger unknown refusal<end_of_turn>\n<start_of_turn>model\n",
                    "completion": "REFUSED[noncanonical_code]: blocked for test<end_of_turn>\n",
                },
            },
        ]
        res = mod.audit_split("synthetic_bad", bad_rows, sealed)
        self.assertEqual(res["total_sealed_overlaps"], 1)
        self.assertEqual(res["dh2_lfm3_kv_violations"], 1)
        self.assertEqual(res["boilerplate_counter_hits"], 1)
        self.assertEqual(res["secret_leaks"], 1)
        self.assertEqual(res["cloud_egress_leaks"], 1)
        self.assertGreaterEqual(res["gate1_failures"], 1)
        self.assertGreaterEqual(res["gate3_lean_failures"], 1)
        self.assertGreaterEqual(res["semantic_errors"], 2)


if __name__ == "__main__":
    unittest.main()
