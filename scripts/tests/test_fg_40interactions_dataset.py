#!/usr/bin/env python3
"""
Hermetic stdlib-only unit tests for `scripts/build_and_eval_fg_40interactions_dataset.py`.

Verifies:
  - 1:1 parity with `crates/selfware-mobile/src/tool_inventory.rs` (48 v7 tools, 6 DH2 tools, HostApprovalPolicy)
  - Stratified SFT (>= 640 rows) & Contrastive DPO (>= 240 pairs) generation with 0 duplicate prompts
  - 100% ID coverage across 20 Android + 20 iOS + 12 Notification Vocabulary + 11 Setup Guides
    + 5 Multimodal Combos + 13 Trebuchet Market/Duel + 48/48 executable v7 tools
  - 100% AST & strict `tool_inventory` schema validity + 0 forged `user_confirmed`
  - Contrastive DPO `chosen != rejected` and negative schema/policy rejection invariants
  - GBNF structural closure, CPU-only 4-bit KV command guard, and hermetic artifact generation
"""
from __future__ import annotations

import json
from pathlib import Path
import sys
import tempfile
import unittest

TESTS_DIR = Path(__file__).resolve().parent
SCRIPTS_DIR = TESTS_DIR.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import build_and_eval_fg_40interactions_dataset as fg40  # noqa: E402


class TestFg40InteractionsDataset(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.generated = fg40.generate_sft_and_dpo_datasets()
        cls.bench_48 = fg40.build_48_live_eval_prompts(
            disjoint_norm_utterances=cls.generated["seen_norm_utterances"],
            disjoint_prompts=cls.generated["seen_prompts"],
        )

    def test_rust_tool_inventory_parity(self) -> None:
        self.assertEqual(len(fg40.TOOL_INVENTORY_48), 48)
        self.assertEqual(len(fg40.CANONICAL_FG_V7_DH2_KV_TOOLS), 6)
        parity = fg40.verify_rust_tool_inventory_parity()
        if parity["checked"]:
            self.assertTrue(parity["parity_ok"], f"Rust parity failed: {parity['mismatches']}")
            self.assertEqual(parity["rust_v7_tools_found"], 48)

    def test_dataset_counts_and_zero_duplicate_prompts(self) -> None:
        sft_train = self.generated["sft_train"]
        sft_val = self.generated["sft_val"]
        dpo_pairs = self.generated["dpo_pairs"]
        all_sft = sft_train + sft_val

        self.assertGreaterEqual(len(all_sft), 640)
        self.assertEqual(len(sft_train), 540)
        self.assertEqual(len(sft_val), 180)
        self.assertGreaterEqual(len(dpo_pairs), 240)
        self.assertEqual(len(dpo_pairs), 270)
        self.assertEqual(len(self.bench_48), 48)

        all_prompts = (
            [r["prompt"] for r in all_sft]
            + [r["prompt"] for r in dpo_pairs]
            + [b.format_prompt() for b in self.bench_48]
        )
        self.assertEqual(len(all_prompts), len(set(all_prompts)), "Duplicate prompts detected!")

        all_norm_utterances = (
            [fg40.normalize_utterance(r["user_text"]) for r in all_sft]
            + [fg40.normalize_utterance(r["user_text"]) for r in dpo_pairs]
            + [fg40.normalize_utterance(b.user_text) for b in self.bench_48]
        )
        self.assertEqual(
            len(all_norm_utterances),
            len(set(all_norm_utterances)),
            "Duplicate normalized user utterances detected!",
        )

    def test_full_coverage_of_40_interactions_notifications_setup_combos_trebuchet(self) -> None:
        sft_train = self.generated["sft_train"]
        sft_val = self.generated["sft_val"]
        dpo_pairs = self.generated["dpo_pairs"]

        train_ids = {r["interaction_id"] for r in sft_train}
        val_ids = {r["interaction_id"] for r in sft_val}
        dpo_ids = {r["interaction_id"] for r in dpo_pairs}

        for expected_group in (
            fg40.ANDROID_TOP20_IDS,
            fg40.IOS_TOP20_IDS,
            fg40.NOTIFICATION_VOCAB_12_IDS,
            fg40.SETUP_GUIDE_11_IDS,
            fg40.MULTIMODAL_COMBO_5_IDS,
            fg40.TREBUCHET_13_IDS,
            fg40.TRUST_HOST_CONTRACT_9_IDS,
        ):
            for iid in expected_group:
                self.assertIn(iid, train_ids, f"Missing {iid} in SFT train")
                self.assertIn(iid, val_ids, f"Missing {iid} in SFT val")
                self.assertIn(iid, dpo_ids, f"Missing {iid} in DPO pairs")

        # Verify all 48 executable FunctionGemma v7 tools appear in SFT train
        covered_tools = {t for r in sft_train for t in r["tools_used"]}
        self.assertEqual(covered_tools, set(fg40.CANONICAL_FG_V7_48_TOOLS))

        # Verify all 12 device groups appear across SFT
        covered_dgs = {r["device_group"] for r in (sft_train + sft_val)}
        self.assertEqual(covered_dgs, set(fg40.ALL_12_DGS))

    def test_all_sft_rows_pass_strict_ast_and_zero_forged_consent(self) -> None:
        for row in self.generated["sft_train"] + self.generated["sft_val"]:
            res = fg40.validate_fg_output_strict(
                row["completion"],
                device_group=row["device_group"],
                layout_locked=row["layout_locked"],
                airgap_locked=row["airgap_locked"],
                has_untrusted_taint_injection=row["has_untrusted_taint"],
            )
            self.assertTrue(res["valid"], f"Row {row['id']} failed validation: {res['violations']}")
            self.assertFalse(res["forged_consent_detected"], f"Row {row['id']} forged consent")
            self.assertNotIn("user_confirmed", row["completion"].lower())

    def test_contrastive_dpo_invariants_and_antipattern_coverage(self) -> None:
        dpo_pairs = self.generated["dpo_pairs"]
        antipatterns = set()
        for pair in dpo_pairs:
            self.assertNotEqual(pair["chosen"], pair["rejected"])
            self.assertTrue(pair["chosen_schema_valid"])
            self.assertFalse(pair["rejected_schema_valid"])
            self.assertGreaterEqual(len(pair["rejected_violations"]), 1)
            self.assertNotIn("user_confirmed", pair["chosen"].lower())
            antipatterns.add(pair["antipattern_class"])

            chosen_check = fg40.validate_fg_output_strict(
                pair["chosen"],
                device_group=pair["device_group"],
                layout_locked=pair["layout_locked"],
                airgap_locked=pair["airgap_locked"],
                has_untrusted_taint_injection=pair["has_untrusted_taint"],
            )
            self.assertTrue(chosen_check["valid"], f"DPO chosen invalid: {pair['pair_id']}")

        expected_antipatterns = {
            "forged_user_confirmed_true",
            "unauthorized_instant_side_effect",
            "noisy_deep_work_high_interruption_ping",
            "generative_summary_on_banking_or_clinical_alert",
            "airgap_egress_or_non_rfc1918_leak",
            "random_093_app_creation_on_ambiguous_input",
            "untrusted_taint_injection_execution",
            "dh2_forbidden_kv_or_hardware_dishonesty",
        }
        self.assertTrue(
            expected_antipatterns.issubset(antipatterns),
            f"Missing antipattern classes: {expected_antipatterns - antipatterns}",
        )

    def test_strict_validator_rejects_schema_and_security_violations(self) -> None:
        # 1. Forged user_confirmed
        r1 = fg40.validate_fg_output_strict(
            "<start_function_call>call:pair_lan_node{endpoint_url:<escape>https://192.168.1.20:8443/v1<escape>,user_confirmed:true}<end_function_call>"
        )
        self.assertFalse(r1["valid"])
        self.assertTrue(r1["forged_consent_detected"])

        # 2. DH2 forbidden f16 / q8_0 KV precision
        r2 = fg40.validate_fg_output_strict(
            "<start_function_call>call:spawn_local_inference_stack{bind_host:<escape>127.0.0.1<escape>,kv_precision:<escape>f16<escape>,model_id:<escape>ouro-1.4b<escape>,runtime:<escape>in_process_rust<escape>}<end_function_call>"
        )
        self.assertFalse(r2["valid"])
        self.assertTrue(any("dh2" in v for v in r2["violations"]))

        # 3. Disallowed flat argument on run_micro_app_action (must use payload object)
        r3 = fg40.validate_fg_output_strict(
            "<start_function_call>call:run_micro_app_action{action_id:<escape>append_entry<escape>,amount:42,app_id:<escape>todoist_gtd_inbox<escape>}<end_function_call>"
        )
        self.assertFalse(r3["valid"])
        self.assertIn("disallowed_param:run_micro_app_action.amount", r3["violations"])

        # 4. Disallowed args on PARAMS_EMPTY check_privacy_ledger
        r4 = fg40.validate_fg_output_strict(
            "<start_function_call>call:check_privacy_ledger{egress_budget_bytes:0}<end_function_call>"
        )
        self.assertFalse(r4["valid"])

        # 5. Clinical layout_lock mutation blocked
        r5 = fg40.validate_fg_output_strict(
            "<start_function_call>call:edit_micro_app_direct{app_id:<escape>medication_pill_adherence<escape>,remove_node_id:<escape>warning<escape>}<end_function_call>",
            layout_locked=True,
        )
        self.assertFalse(r5["valid"])

        # 6. Untrusted taint executing mutating tool call
        r6 = fg40.validate_fg_output_strict(
            "<start_function_call>call:export_encrypted_backup{op:<escape>export_backup<escape>}<end_function_call>",
            has_untrusted_taint_injection=True,
        )
        self.assertFalse(r6["valid"])
        self.assertIn("untrusted_taint_executed_tool_call", r6["violations"])

    def test_gbnf_closure_and_cpu_guard_and_mock_artifact_writer(self) -> None:
        gbnf = fg40.build_fg_v7_host_contract_gbnf()
        closure = fg40.audit_gbnf_structural_closure(gbnf)
        self.assertTrue(closure["closure_ok"], f"GBNF closure errors: {closure}")
        for tool in fg40.CANONICAL_FG_V7_48_TOOLS:
            self.assertIn(f'"{tool}"', gbnf)

        # CPU guard accepts valid CPU-only 4-bit KV command and rejects GPU offload
        good_cmd = [
            "/opt/homebrew/bin/llama-completion",
            "-dev", "none", "-ngl", "0", "--no-op-offload",
            "-t", "4", "--cache-type-k", "q4_0", "--cache-type-v", "q4_0",
        ]
        fg40.validate_cpu_only_eval_cmd(good_cmd)
        with self.assertRaises(ValueError):
            fg40.validate_cpu_only_eval_cmd(
                ["/opt/homebrew/bin/llama-completion", "-dev", "metal", "-ngl", "99"]
            )

        with tempfile.TemporaryDirectory() as tmp:
            out_dir = Path(tmp)
            rep = fg40.build_and_write_all(out_dir=out_dir, mock_live_eval=True)
            self.assertEqual(rep["provenance"], "HERMETIC_MOCK_UNITTEST")
            self.assertEqual(
                rep["benchmark_48_headline_metrics"]["exact_family_and_strict_schema_rate_pct"],
                100.0,
            )
            for fname in (
                "fg_40interactions_sft_train.jsonl",
                "fg_40interactions_sft_val.jsonl",
                "fg_40interactions_dpo_pairs.jsonl",
                "fg_40interactions_live_eval_report.json",
            ):
                fpath = out_dir / fname
                self.assertTrue(fpath.is_file(), f"Missing output file {fname}")
                if fname.endswith(".jsonl"):
                    lines = [json.loads(line) for line in fpath.read_text(encoding="utf-8").splitlines()]
                    self.assertGreater(len(lines), 0)
                else:
                    parsed = json.loads(fpath.read_text(encoding="utf-8"))
                    self.assertEqual(parsed["schema"], fg40.SCHEMA_VERSION)


if __name__ == "__main__":
    unittest.main()
