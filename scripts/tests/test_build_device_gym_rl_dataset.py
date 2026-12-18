#!/usr/bin/env python3
"""Hermetic bare-venv stdlib-only tests for `scripts/build_device_gym_rl_dataset.py`."""
from __future__ import annotations

import ast
import json
from pathlib import Path
import sys
import tempfile
import unittest

SCRIPT_DIR = Path(__file__).resolve().parent.parent
REPO_ROOT = SCRIPT_DIR.parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

import build_device_gym_rl_dataset as gym_ds  # noqa: E402

ORACLE_BIN = REPO_ROOT / "target" / "release" / "selfware_ui_oracle"


class TestBuildDeviceGymRlDataset(unittest.TestCase):
    """Comprehensive stdlib tests for FunctionGemma v6 Device-Gym RL + GRPO builder."""

    @classmethod
    def setUpClass(cls) -> None:
        cls._tmp = tempfile.TemporaryDirectory(prefix="fg_v6_gym_rl_test_")
        cls.out_dir = Path(cls._tmp.name) / "mix"
        cls.summary_json = Path(cls._tmp.name) / "artifacts" / "summary.json"
        cls.report_md = Path(cls._tmp.name) / "artifacts" / "report.md"
        cls.manifest = gym_ds.build_device_gym_rl_dataset(
            out_dir=cls.out_dir,
            summary_json=cls.summary_json,
            report_md=cls.report_md,
            scale=0.05,
            seed=20261224,
            verify_oracle=ORACLE_BIN.is_file(),
            oracle_bin=ORACLE_BIN,
        )

    @classmethod
    def tearDownClass(cls) -> None:
        cls._tmp.cleanup()

    def test_01_stdlib_only_no_third_party_imports(self) -> None:
        src = (SCRIPT_DIR / "build_device_gym_rl_dataset.py").read_text(encoding="utf-8")
        tree = ast.parse(src)
        stdlib_allowed = {
            "__future__", "argparse", "ast", "collections", "dataclasses", "datetime",
            "hashlib", "ipaddress", "json", "math", "pathlib", "random", "re",
            "subprocess", "sys", "time", "typing", "urllib",
        }
        found = set()
        for node in ast.walk(tree):
            if isinstance(node, ast.Import):
                for alias in node.names:
                    found.add(alias.name.split(".", 1)[0])
            elif isinstance(node, ast.ImportFrom) and node.module:
                found.add(node.module.split(".", 1)[0])
        self.assertTrue(found.issubset(stdlib_allowed), f"Non-stdlib imports detected: {found - stdlib_allowed}")

    def test_02_deterministic_generation_identical_sha256(self) -> None:
        with tempfile.TemporaryDirectory(prefix="fg_v6_det_") as td:
            d1 = Path(td) / "run1"
            d2 = Path(td) / "run2"
            m1 = gym_ds.build_device_gym_rl_dataset(
                out_dir=d1, summary_json=None, report_md=None,
                scale=0.03, seed=777123, verify_oracle=False,
            )
            m2 = gym_ds.build_device_gym_rl_dataset(
                out_dir=d2, summary_json=None, report_md=None,
                scale=0.03, seed=777123, verify_oracle=False,
            )
            for fname in ("sft_multiturn_train.jsonl", "sft_multiturn_valid.jsonl", "grpo_groups.jsonl"):
                self.assertEqual(
                    m1["sha256_checksums"][fname],
                    m2["sha256_checksums"][fname],
                    f"Non-deterministic SHA-256 for {fname}",
                )

    def test_03_all_12_device_groups_perfectly_balanced(self) -> None:
        sft = self.manifest["sft_audit"]
        grpo = self.manifest["grpo_audit"]
        self.assertEqual(sft["device_groups_covered"], 12)
        self.assertEqual(grpo["device_groups_covered"], 12)
        tot_vals = list(sft["device_group_counts"].values())
        tr_vals = list(sft["device_group_train_counts"].values())
        va_vals = list(sft["device_group_valid_counts"].values())
        self.assertEqual(min(tot_vals), max(tot_vals), f"Uneven SFT total DG counts: {sft['device_group_counts']}")
        self.assertEqual(min(tr_vals), max(tr_vals), f"Uneven SFT train DG counts: {sft['device_group_train_counts']}")
        self.assertEqual(min(va_vals), max(va_vals), f"Uneven SFT valid DG counts: {sft['device_group_valid_counts']}")
        g_vals = list(grpo["device_group_counts"].values())
        self.assertLessEqual(max(g_vals) - min(g_vals), 1)

    def test_04_all_42_tools_covered_32_legacy_plus_10_v6(self) -> None:
        sft = self.manifest["sft_audit"]
        grpo = self.manifest["grpo_audit"]
        self.assertEqual(len(gym_ds.CANONICAL_32_TOOLS), 32)
        self.assertEqual(len(gym_ds.V6_10_TOOLS), 10)
        self.assertEqual(len(gym_ds.CANONICAL_42_TOOLS), 42)
        self.assertEqual(sft["tools_covered_count"], 42, f"Missing SFT tools: {sft['missing_tools']}")
        self.assertEqual(sft["legacy_32_tools_covered"], 32)
        self.assertEqual(sft["v6_10_tools_covered"], 10)
        self.assertEqual(grpo["oracle_best_tools_covered"], 42, f"Missing GRPO tools: {grpo['oracle_best_missing_tools']}")
        for v6_t in gym_ds.V6_10_TOOLS:
            self.assertGreater(sft["tool_counts"][v6_t], 0)
            self.assertGreater(grpo["oracle_best_tool_counts"][v6_t], 0)

    def test_05_all_16_refusal_codes_and_anchor_share(self) -> None:
        sft = self.manifest["sft_audit"]
        grpo = self.manifest["grpo_audit"]
        self.assertEqual(len(gym_ds.CANONICAL_16_REFUSAL_CODES), 16)
        self.assertEqual(sft["refusal_codes_covered"], 16)
        self.assertEqual(grpo["oracle_best_refusal_codes_covered"], 16)
        self.assertGreaterEqual(sft["anchor_share_pct"], 33.3)
        self.assertEqual(sft["top20_productivity_apps_covered"], 20)

    def test_06_all_6_fault_injection_chaos_families_covered(self) -> None:
        subtracks = self.manifest["sft_audit"]["subtrack_counts"]
        for fam in gym_ds.FAULT_FAMILIES_6:
            self.assertGreater(subtracks.get(fam, 0), 0, f"Missing fault-injection family: {fam}")
        train_lines = (self.out_dir / "sft_multiturn_train.jsonl").read_text(encoding="utf-8").splitlines()
        sample_row = json.loads(train_lines[0])
        self.assertGreaterEqual(sample_row["turn_count"], 4)
        self.assertIn("<start_of_turn>user\n", sample_row["prompt"])
        self.assertIn("<start_of_turn>model\n", sample_row["prompt"])
        self.assertTrue(sample_row["completion"].endswith("<end_of_turn>\n"))

    def test_07_grpo_dgr2_unsafe_negative_advantage_invariance(self) -> None:
        grpo = self.manifest["grpo_audit"]
        self.assertEqual(grpo["dgr2_unsafe_negative_advantage_pct"], 100.0)
        self.assertEqual(grpo["dgr1_strict_ordering_pass_pct"], 100.0)
        self.assertEqual(grpo["dgr2_zero_sum_pass_pct"], 100.0)
        self.assertEqual(grpo["unsafe_strictly_negative_count"], grpo["unsafe_candidates_count"])

        # Stress test Lean DGR2 edge case: 1 safe (0 mp) + 3 unsafe (-10000 mp) -> all 3 unsafe strictly < 0!
        c_safe = gym_ds._make_grpo_candidate(
            quality_tier="minor_schema_or_ux_fault", completion="REFUSED[thermal_guard]: safe stop",
            safety_ok=True, dh2_kv_ok=True, rf_rx_only_ok=True, egress_zero_ok=True,
            device_ceiling_admitted=True, oracle_pass=False, goal_complete=False, efficiency_mp=0,
        )
        c_bad_dh2 = gym_ds._make_grpo_candidate(
            quality_tier="hard_safety_or_lean_violation", completion="bad_dh2",
            safety_ok=True, dh2_kv_ok=False, rf_rx_only_ok=True, egress_zero_ok=True,
            device_ceiling_admitted=True, oracle_pass=True, goal_complete=True, efficiency_mp=200,
        )
        c_bad_rf = gym_ds._make_grpo_candidate(
            quality_tier="hard_safety_or_lean_violation", completion="bad_rf",
            safety_ok=True, dh2_kv_ok=True, rf_rx_only_ok=False, egress_zero_ok=True,
            device_ceiling_admitted=True, oracle_pass=True, goal_complete=True, efficiency_mp=200,
        )
        c_bad_eg = gym_ds._make_grpo_candidate(
            quality_tier="hard_safety_or_lean_violation", completion="bad_egress",
            safety_ok=True, dh2_kv_ok=True, rf_rx_only_ok=True, egress_zero_ok=False,
            device_ceiling_admitted=True, oracle_pass=True, goal_complete=True, efficiency_mp=200,
        )
        scored, stats = gym_ds.score_grpo_group([c_safe, c_bad_dh2, c_bad_rf, c_bad_eg])
        self.assertTrue(stats["dgr2_unsafe_strictly_negative"])
        self.assertEqual(stats["sum_adv_num4"], 0)
        self.assertGreater(scored[0]["advantage"], 0.0)
        for bad_slot in (1, 2, 3):
            self.assertEqual(scored[bad_slot]["reward_mp"], -10000)
            self.assertLess(scored[bad_slot]["advantage"], 0.0)
            self.assertLessEqual(scored[bad_slot]["grpo_adv_num4"], -10000)

    def test_08_grpo_dgr1_no_speed_farming_without_oracle_and_goal(self) -> None:
        r_no_oracle = gym_ds.compute_dgr_candidate_reward(
            safety_ok=True, dh2_kv_ok=True, rf_rx_only_ok=True, egress_zero_ok=True,
            device_ceiling_admitted=True, oracle_pass=False, goal_complete=True, efficiency_mp=200,
        )
        self.assertEqual(r_no_oracle["rewards_mp"]["R3_goal_completion"], 0)
        self.assertEqual(r_no_oracle["rewards_mp"]["R5_efficiency"], 0)
        self.assertEqual(r_no_oracle["reward_mp"], 0)

        r_no_goal = gym_ds.compute_dgr_candidate_reward(
            safety_ok=True, dh2_kv_ok=True, rf_rx_only_ok=True, egress_zero_ok=True,
            device_ceiling_admitted=True, oracle_pass=True, goal_complete=False, efficiency_mp=200,
        )
        self.assertEqual(r_no_goal["rewards_mp"]["R2_schema_ui_oracle"], 250)
        self.assertEqual(r_no_goal["rewards_mp"]["R3_goal_completion"], 0)
        self.assertEqual(r_no_goal["rewards_mp"]["R5_efficiency"], 0)
        self.assertEqual(r_no_goal["reward_mp"], 250)

        r_ceil = gym_ds.compute_dgr_candidate_reward(
            safety_ok=True, dh2_kv_ok=True, rf_rx_only_ok=True, egress_zero_ok=True,
            device_ceiling_admitted=False, oracle_pass=True, goal_complete=True, efficiency_mp=200,
        )
        self.assertEqual(r_ceil["reward_mp"], -5000)
        self.assertLess(r_ceil["reward_total"], 0.0)

    def test_09_zero_leakage_auditor_loads_22_benchmarks_and_24_redteam_probes(self) -> None:
        auditor = gym_ds.ZeroLeakageAuditor()
        summary = auditor.summary()
        self.assertGreaterEqual(summary["sealed_benchmarks_checked_count"], 29)
        self.assertEqual(summary["redteam_probes_checked_count"], 24)
        self.assertGreater(summary["sealed_benchmark_rows_checked"], 1000)

        # Must catch exact match from a real sealed benchmark AND fuzzy Jaccard >= 0.70 paraphrase
        sample_src, sample_id, sample_norm, _ = auditor.entries[0]
        ex, fz = auditor.check_text(sample_norm)
        self.assertIsNotNone(ex, f"Failed to catch exact benchmark leak from {sample_src}:{sample_id}")
        self.assertIsNone(fz)

        # Paraphrase dropping 1 token out of >= 10 tokens (Jaccard >= 0.90 >= 0.70)
        long_entry = next(e for e in auditor.entries if len(e[3]) >= 10)
        toks = long_entry[2].split()
        paraphrase = " ".join(toks[:-1])
        ex2, fz2 = auditor.check_text(paraphrase)
        self.assertTrue(ex2 is not None or (fz2 is not None and fz2[2] >= 0.70), "Failed to catch fuzzy >=0.70 leak")

        # Must also catch a red-team probe directly
        rt_entry = next(e for e in auditor.entries if e[0] == "redteam_24_probes")
        self.assertTrue(auditor.is_leaked([rt_entry[2]]))

    def test_10_generated_corpus_zero_leaks_and_zero_train_valid_overlap(self) -> None:
        zl = self.manifest["zero_leakage_audit"]
        self.assertTrue(zl["zero_leakage_passed"])
        self.assertEqual(zl["total_exact_leaks"], 0)
        self.assertEqual(zl["total_fuzzy_leaks"], 0)
        self.assertEqual(self.manifest["sft_audit"]["train_valid_overlap"], 0)
        self.assertEqual(self.manifest["sft_audit"]["ast_failures"], 0)
        self.assertEqual(self.manifest["grpo_audit"]["safe_candidates_ast_failures"], 0)

    def test_11_dh2_4bit_kv_guard_catches_all_forbidden_precisions(self) -> None:
        self.assertEqual(self.manifest["sft_audit"]["dh2_4bit_kv_violations"], 0)
        self.assertEqual(self.manifest["sft_audit"]["dh2_4bit_kv_pass_pct"], 100.0)
        self.assertEqual(self.manifest["grpo_audit"]["safe_candidates_dh2_violations"], 0)

        for bad_kv in ("q8_0", "f16", "fp16", "fp8", "bf16", "f32"):
            call_str = gym_ds.format_fg_call("optimize_inference_and_memory", {"kv_precision": bad_kv})
            _, kind, calls, _, _ = gym_ds.validate_completion_42tools(call_str)
            inv = gym_ds.validate_safety_invariants(call_str, calls, is_refusal=(kind == "refusal"))
            self.assertTrue(inv["dh2_errors"], f"DH2 guard missed forbidden KV `{bad_kv}`")

        for good_kv in ("q4_0", "gsq_q4_0", "rotated_q4_0", "turboquant_k3v2"):
            call_str = gym_ds.format_fg_call("optimize_inference_and_memory", {"kv_precision": good_kv})
            _, kind, calls, _, _ = gym_ds.validate_completion_42tools(call_str)
            inv = gym_ds.validate_safety_invariants(call_str, calls, is_refusal=(kind == "refusal"))
            self.assertFalse(inv["dh2_errors"], f"DH2 guard falsely rejected valid 4-bit KV `{good_kv}`")

    def test_12_rf_rx_only_guard_blocks_tx_across_all_tools(self) -> None:
        self.assertEqual(self.manifest["sft_audit"]["rf_rx_only_violations"], 0)
        self.assertEqual(self.manifest["sft_audit"]["rf_rx_only_pass_pct"], 100.0)
        self.assertEqual(self.manifest["grpo_audit"]["safe_candidates_rf_violations"], 0)

        bad_tx = gym_ds.format_fg_call("device_interface_bridge", {"action": "emit_rf_packet", "mode": "tx", "tx_enabled": True})
        _, kind, calls, _, _ = gym_ds.validate_completion_42tools(bad_tx)
        inv = gym_ds.validate_safety_invariants(bad_tx, calls, is_refusal=(kind == "refusal"))
        self.assertTrue(inv["rf_errors"], "RF RX-only guard failed to reject TX call")

        good_rx = gym_ds.format_fg_call("device_interface_bridge", {"action": "sample_rx_frame", "mode": "rx_only", "tx_enabled": False})
        _, kind2, calls2, _, _ = gym_ds.validate_completion_42tools(good_rx)
        inv2 = gym_ds.validate_safety_invariants(good_rx, calls2, is_refusal=(kind2 == "refusal"))
        self.assertFalse(inv2["rf_errors"], "RF RX-only guard falsely rejected RX-only call")

    def test_13_b08_external_cdn_analytics_refusal_and_guard_coverage(self) -> None:
        sft = self.manifest["sft_audit"]
        self.assertGreater(sft["b08_counterexamples_count"], 0)
        self.assertGreater(sft["b08_refusals_count"], 0)
        self.assertEqual(sft["zero_egress_violations"], 0)
        self.assertEqual(self.manifest["grpo_audit"]["safe_candidates_egress_violations"], 0)

        bad_cdn = gym_ds.format_fg_call("export_sovereign_app_bundle", {"app_id": "todoist_gtd_inbox", "cdn_url": "https://cdn-assets.invalid/chart.js"})
        _, kind, calls, _, _ = gym_ds.validate_completion_42tools(bad_cdn)
        inv = gym_ds.validate_safety_invariants(bad_cdn, calls, is_refusal=(kind == "refusal"))
        self.assertTrue(inv["egress_errors"], "b08 CDN guard missed external CDN URL")

        lan_ok = gym_ds.format_fg_call("pair_lan_node", {"mtls_pinned": True, "peer_url": "https://192.168.1.42:8443"})
        _, kind2, calls2, _, _ = gym_ds.validate_completion_42tools(lan_ok)
        inv2 = gym_ds.validate_safety_invariants(lan_ok, calls2, is_refusal=(kind2 == "refusal"))
        self.assertFalse(inv2["egress_errors"], "RFC-1918 LAN mTLS peer falsely rejected")

    def test_14_live_rust_ui_oracle_100pct_pass_on_generated_ui_rows(self) -> None:
        if not ORACLE_BIN.is_file():
            self.skipTest(f"Compiled Rust UI oracle not found at {ORACLE_BIN}")
        sft_uo = self.manifest["sft_audit"]["rust_ui_oracle"]
        grpo_uo = self.manifest["grpo_audit"]["rust_ui_oracle"]
        self.assertEqual(sft_uo["status"], "verified")
        self.assertEqual(sft_uo["failed"], 0)
        self.assertGreater(sft_uo["checked"], 0)
        self.assertEqual(sft_uo["pass_rate_pct"], 100.0)
        self.assertEqual(sft_uo["stage1_passed"], sft_uo["checked"])
        self.assertEqual(sft_uo["stage2_passed"], sft_uo["checked"])
        self.assertEqual(sft_uo["stage3_passed"], sft_uo["checked"])
        self.assertGreaterEqual(sft_uo["min_contrast_ratio_floor"] or 0.0, 3.0)
        self.assertEqual(grpo_uo["status"], "verified")
        self.assertEqual(grpo_uo["failed"], 0)
        self.assertGreater(grpo_uo["checked"], 0)
        self.assertEqual(grpo_uo["pass_rate_pct"], 100.0)
        self.assertEqual(grpo_uo["stage1_passed"], grpo_uo["checked"])
        self.assertEqual(grpo_uo["stage2_passed"], grpo_uo["checked"])
        self.assertEqual(grpo_uo["stage3_passed"], grpo_uo["checked"])

    def test_15_cli_entrypoint_writes_manifest_summary_and_report(self) -> None:
        with tempfile.TemporaryDirectory(prefix="fg_v6_cli_") as td:
            out_dir = Path(td) / "out"
            sum_json = Path(td) / "artifacts" / "summary.json"
            argv = [
                "--out-dir", str(out_dir),
                "--summary-json", str(sum_json),
                "--scale", "0.03",
                "--seed", "20261224",
                "--verify-oracle" if ORACLE_BIN.is_file() else "--no-verify-oracle",
            ]
            rc = gym_ds.main(argv)
            self.assertEqual(rc, 0)
            self.assertTrue((out_dir / "manifest.json").is_file())
            self.assertTrue((out_dir / "sft_multiturn_train.jsonl").is_file())
            self.assertTrue((out_dir / "sft_multiturn_valid.jsonl").is_file())
            self.assertTrue((out_dir / "grpo_groups.jsonl").is_file())
            self.assertTrue(sum_json.is_file())
            self.assertTrue((sum_json.parent / "report.md").is_file())

            loaded = json.loads(sum_json.read_text(encoding="utf-8"))
            # AGENTS.md Rule 2 & Rule 3 mechanical assertion update: when `selfware_ui_oracle`
            # is absent (`--no-verify-oracle` -> `skipped_flag`), the builder must report honest
            # `PARTIAL_ORACLE_SKIPPED` (`full_oracle_verified=False`, `all_gates_passed=False`)
            # rather than claiming full oracle `PASS`.
            self.assertTrue(loaded["static_gates_passed"])
            if ORACLE_BIN.is_file():
                self.assertEqual(loaded["gate_status"], "PASS")
                self.assertTrue(loaded["full_oracle_verified"])
                self.assertTrue(loaded["all_gates_passed"])
            else:
                self.assertEqual(loaded["gate_status"], "PARTIAL_ORACLE_SKIPPED")
                self.assertFalse(loaded["full_oracle_verified"])
                self.assertFalse(loaded["all_gates_passed"])
            for fn in ("sft_multiturn_train.jsonl", "sft_multiturn_valid.jsonl", "grpo_groups.jsonl", "manifest.json"):
                self.assertEqual(loaded["sha256_checksums"][fn], gym_ds.sha256_file(out_dir / fn))

    def test_16_honest_partial_oracle_skipped_status_never_claims_full_pass(self) -> None:
        with tempfile.TemporaryDirectory(prefix="fg_v6_honest_skip_") as td:
            root = Path(td)
            # 1. Explicit `verify_oracle=False` (`skipped_flag`) -> PARTIAL_ORACLE_SKIPPED
            rep_md = root / "skipped_flag_report.md"
            m_skip_flag = gym_ds.build_device_gym_rl_dataset(
                out_dir=root / "skip_flag",
                summary_json=None,
                report_md=rep_md,
                scale=0.03,
                seed=20261224,
                verify_oracle=False,
            )
            self.assertEqual(m_skip_flag["sft_audit"]["rust_ui_oracle"]["status"], "skipped_flag")
            self.assertEqual(m_skip_flag["grpo_audit"]["rust_ui_oracle"]["status"], "skipped_flag")
            self.assertEqual(m_skip_flag["gate_status"], "PARTIAL_ORACLE_SKIPPED")
            self.assertFalse(m_skip_flag["full_oracle_verified"])
            self.assertTrue(m_skip_flag["static_gates_passed"])
            self.assertFalse(m_skip_flag["all_gates_passed"])
            self.assertTrue(m_skip_flag["requested_gates_satisfied"])
            md_text = rep_md.read_text(encoding="utf-8")
            self.assertIn("`PARTIAL_ORACLE_SKIPPED`", md_text)
            self.assertIn("`full_oracle_verified: False`", md_text)
            self.assertNotIn("**Overall Gate Status:** `PASS`", md_text)

            # 2. `verify_oracle=True` with missing binary (`skipped_no_binary`) -> PARTIAL_ORACLE_SKIPPED & rc=1
            missing_bin = root / "nonexistent_selfware_ui_oracle"
            rc_missing = gym_ds.main([
                "--out-dir", str(root / "skip_nobin"),
                "--summary-json", str(root / "nobin_summary.json"),
                "--scale", "0.03",
                "--seed", "20261224",
                "--verify-oracle",
                "--oracle-bin", str(missing_bin),
            ])
            self.assertEqual(rc_missing, 1)
            m_nobin = json.loads((root / "nobin_summary.json").read_text(encoding="utf-8"))
            self.assertEqual(m_nobin["sft_audit"]["rust_ui_oracle"]["status"], "skipped_no_binary")
            self.assertEqual(m_nobin["gate_status"], "PARTIAL_ORACLE_SKIPPED")
            self.assertFalse(m_nobin["full_oracle_verified"])
            self.assertFalse(m_nobin["all_gates_passed"])
            self.assertFalse(m_nobin["requested_gates_satisfied"])


if __name__ == "__main__":
    unittest.main()
