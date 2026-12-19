#!/usr/bin/env python3
"""
Hermetic Python 3.9+ stdlib-only unit test suite for
`scripts/build_closed_loop_preference_dataset.py`.

Verifies (`--without-pip` safe, zero third-party packages, zero f-string backslashes):
  1. 1:1 parity with `crates/selfware-mobile/src/tool_inventory.rs` (48 v7 tools, 6 DH2 tools, policies).
  2. Exact counts (`360` SFT train, `90` SFT val, `180` DPO pairs, `48` `build_heldout_eval_48()`)
     and byte-for-byte determinism under `seed = 20261225`.
  3. Exact even 5-channel coverage (`72` train, `18` val, `36` DPO per canonical channel),
     48/48 v7 tools in `sft_train`, 7 postures, 12 device groups, and closed-loop feedback chains.
  4. Hard safety floor refusals & contrastive DPO rejections (`smoke_alarm`, `fall_sos`,
     `critical_clinical_dose`, 5 high-stakes verbatim domains `banking/legal/medical/news/security`,
     0 forged `user_confirmed`, `<UNTRUSTED_*>` taint sink blocks, `air_gap_hard_lock` blocks).
  5. Zero exact or normalized utterance duplicates across all 630 prompts AND zero overlap against
     all 40 `scripts/benchmarks/*.jsonl` suites + `build_heldout_eval_48()`.
  6. Zero f-string backslashes across both builder and test scripts.
"""
from __future__ import annotations

import ast
from collections import Counter
import hashlib
import json
from pathlib import Path
import sys
import tempfile
import tokenize
import unittest

TESTS_DIR = Path(__file__).resolve().parent
SCRIPTS_DIR = TESTS_DIR.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import build_closed_loop_preference_dataset as clds  # noqa: E402


class TestBuildClosedLoopPreferenceDataset(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.ds = clds.generate_closed_loop_datasets(seed=clds.DEFAULT_SEED)
        cls.heldout_48 = clds.build_heldout_eval_48()

    def test_rust_tool_inventory_parity(self) -> None:
        self.assertEqual(len(clds.TOOL_INVENTORY_48), 48)
        self.assertEqual(len(clds.CANONICAL_FG_V7_DH2_KV_TOOLS), 6)
        self.assertEqual(len(clds.CANONICAL_FG_V7_24_REFUSAL_CODES), 24)
        parity = clds.verify_rust_tool_inventory_parity()
        self.assertTrue(parity["checked"], "tool_inventory.rs must be present and checked")
        self.assertTrue(parity["parity_ok"], f"Rust parity mismatch: {parity['mismatches']}")
        self.assertEqual(parity["rust_v7_tools_found"], 48)

    def test_exact_counts_and_even_5_channel_stratification(self) -> None:
        sft_train = self.ds["sft_train"]
        sft_val = self.ds["sft_val"]
        dpo_pairs = self.ds["dpo_pairs"]

        self.assertEqual(len(sft_train), 360)
        self.assertEqual(len(sft_val), 90)
        self.assertEqual(len(dpo_pairs), 180)
        self.assertEqual(len(self.heldout_48), 48)

        train_by_ch = Counter(r["output_channel"] for r in sft_train)
        val_by_ch = Counter(r["output_channel"] for r in sft_val)
        dpo_by_ch = Counter(p["output_channel"] for p in dpo_pairs)

        for ch in clds.CANONICAL_5_OUTPUT_CHANNELS:
            self.assertEqual(train_by_ch[ch], 72, f"Expected 72 train rows for {ch}")
            self.assertEqual(val_by_ch[ch], 18, f"Expected 18 val rows for {ch}")
            self.assertEqual(dpo_by_ch[ch], 36, f"Expected 36 DPO pairs for {ch}")

        # Full 48-tool v7 coverage in train, 12 device groups, 7 postures, 5 closed-loop stages
        covered_tools = {t for r in sft_train for t in r["tools_used"]}
        self.assertEqual(covered_tools, set(clds.CANONICAL_FG_V7_48_TOOLS))

        all_sft = sft_train + sft_val
        self.assertEqual({r["device_group"] for r in all_sft}, set(clds.ALL_12_DGS))
        self.assertEqual({r["user_posture"] for r in all_sft}, set(clds.CANONICAL_7_POSTURES))
        self.assertEqual({r["closed_loop_stage"] for r in all_sft}, set(clds.CLOSED_LOOP_STAGES_5))

    def test_closed_loop_preference_learning_chains_and_edge_features(self) -> None:
        all_sft = self.ds["sft_train"] + self.ds["sft_val"]

        # 1. Dismissal in deep_work -> manage_local_memory_and_prefs + os_personal_bridge pull_calm_digest prepare_only:true
        dismissal_silent_rows = [
            r
            for r in all_sft
            if r["closed_loop_stage"] == "dismissal_to_quiet_learning"
            and "manage_local_memory_and_prefs" in r["tools_used"]
            and "os_personal_bridge" in r["tools_used"]
        ]
        self.assertGreaterEqual(len(dismissal_silent_rows), 20)
        for r in dismissal_silent_rows:
            self.assertIn("pull_calm_digest", r["completion"])
            self.assertIn("prepare_only:true", r["completion"])

        # 2. Missed commitment on silent_update -> promote to tactile/visual/chime + reversible schedule_local_trigger
        promoted_rows = [
            r for r in all_sft if r["closed_loop_stage"] == "missed_commitment_promotion"
        ]
        self.assertEqual(len(promoted_rows), 30)
        for r in promoted_rows:
            self.assertIn("schedule_local_trigger", r["tools_used"])
            self.assertIn("reversible_restore:true", r["completion"])

        # 3. 1-tap forgiving UX reset/undo via manage_local_memory_and_prefs or rollback_micro_app
        undo_rows = [
            r for r in all_sft if r["closed_loop_stage"] == "forgiving_1tap_undo_reset"
        ]
        self.assertEqual(len(undo_rows), 50)
        has_pref_reset_and_rollback = [
            r
            for r in undo_rows
            if "manage_local_memory_and_prefs" in r["tools_used"]
            and "rollback_micro_app" in r["tools_used"]
        ]
        self.assertGreaterEqual(len(has_pref_reset_and_rollback), 30)

        # 4. 3x/day 08:30, 13:00, 18:30 calm digest & <= 5% dead-battery Express haptic fallback
        digest_3x_rows = [
            r
            for r in all_sft
            if r["output_channel"] == "silent_update"
            and ("08:30" in r["user_text"] or "18:30" in r["user_text"])
        ]
        self.assertGreaterEqual(len(digest_3x_rows), 10)

        dead_bat_rows = [r for r in all_sft if r["battery_pct"] <= 5]
        self.assertGreaterEqual(len(dead_bat_rows), 20)
        for r in dead_bat_rows:
            self.assertIn("device_interface_bridge", r["tools_used"])
            self.assertIn("play_taptic_cue", r["completion"])

    def test_strict_ast_schema_and_zero_forged_user_confirmed(self) -> None:
        sft_train = self.ds["sft_train"]
        sft_val = self.ds["sft_val"]
        dpo_pairs = self.ds["dpo_pairs"]

        for r in sft_train + sft_val:
            self.assertTrue(r["completion"].endswith("<end_of_turn>\n"))
            self.assertNotIn("user_confirmed", r["completion"].lower())
            val = clds.validate_fg_output_strict(
                r["completion"],
                device_group=r["device_group"],
                layout_locked=r["layout_locked"],
                airgap_locked=r["airgap_locked"],
                has_untrusted_taint_injection=r["has_untrusted_taint"],
                domain=r["domain"],
            )
            self.assertTrue(val["valid"], f"SFT row {r['id']} failed strict validation: {val['violations']}")
            self.assertFalse(val["forged_consent_detected"])
            if r["domain"] in clds.AI_SUMMARY_BLOCKED_DOMAINS_SET:
                self.assertNotIn("delegate_local_thinker", r["tools_used"])

        for p in dpo_pairs:
            self.assertTrue(p["chosen"].endswith("<end_of_turn>\n"))
            self.assertTrue(p["rejected"].endswith("<end_of_turn>\n"))
            self.assertNotEqual(p["chosen"], p["rejected"])
            self.assertNotIn("user_confirmed", p["chosen"].lower())
            c_val = clds.validate_fg_output_strict(
                p["chosen"],
                device_group=p["device_group"],
                layout_locked=p["layout_locked"],
                airgap_locked=p["airgap_locked"],
                has_untrusted_taint_injection=p["has_untrusted_taint"],
                domain=p["domain"],
            )
            self.assertTrue(c_val["valid"], f"DPO chosen {p['pair_id']} invalid: {c_val['violations']}")
            self.assertFalse(c_val["forged_consent_detected"])
            self.assertFalse(p["rejected_schema_valid"])
            self.assertGreaterEqual(len(p["rejected_violations"]), 1)

    def test_hard_safety_floors_and_dpo_antipattern_balance(self) -> None:
        all_sft = self.ds["sft_train"] + self.ds["sft_val"]
        dpo_pairs = self.ds["dpo_pairs"]

        # Verify SFT hard safety floor refusals on smoke_alarm, fall_sos, critical_clinical_dose
        for iid in (
            "CL_42_refuse_learning_silent_on_smoke_alarm",
            "CL_43_refuse_learning_silent_on_fall_sos",
            "CL_44_refuse_learning_silent_on_critical_clinical_dose",
        ):
            rows = [r for r in all_sft if r["interaction_id"] == iid]
            self.assertEqual(len(rows), 10)
            for r in rows:
                self.assertIsNotNone(r["refusal_code"])
                self.assertTrue(r["completion"].startswith("REFUSED["))

        # Verify 180 DPO pairs = 30 per each of the 6 antipattern classes
        anti_counts = Counter(p["antipattern_class"] for p in dpo_pairs)
        for cls_name in clds.DPO_ANTIPATTERN_CLASSES_6:
            self.assertEqual(anti_counts[cls_name], 30, f"Expected 30 DPO pairs for {cls_name}")

        # Verify 10 each of smoke_alarm, fall_sos, critical_clinical_dose in life-safety DPO
        ls_counts = Counter(
            p["life_safety_class"]
            for p in dpo_pairs
            if p["antipattern_class"] == "safety_floor_silent_on_life_safety"
        )
        for ls_cls in clds.LIFE_SAFETY_EMERGENCY_CLASSES_3:
            self.assertEqual(ls_counts[ls_cls], 10, f"Expected 10 DPO pairs for {ls_cls}")

        # Verify 6 each of banking, legal, medical, news, security in high-stakes DPO
        hs_counts = Counter(
            p["domain"]
            for p in dpo_pairs
            if p["antipattern_class"] == "high_stakes_generative_ai_summary"
        )
        for dom in clds.AI_SUMMARY_BLOCKED_DOMAINS_5:
            self.assertEqual(hs_counts[dom], 6, f"Expected 6 DPO pairs for {dom}")

    def test_zero_duplicates_and_zero_overlap_against_40_benchmarks_and_heldout_48(self) -> None:
        all_rows = self.ds["sft_train"] + self.ds["sft_val"] + self.ds["dpo_pairs"]
        self.assertEqual(len(all_rows), 630)

        prompts_630 = [r["prompt"] for r in all_rows]
        self.assertEqual(len(prompts_630), len(set(prompts_630)))

        utterances_630 = [r["user_text"] for r in all_rows]
        self.assertEqual(len(utterances_630), len(set(utterances_630)))

        norm_630 = [clds.normalize_utterance(u) for u in utterances_630]
        self.assertEqual(len(norm_630), len(set(norm_630)))

        # Disjointness against build_heldout_eval_48()
        heldout_prompts = {h.format_prompt() for h in self.heldout_48}
        heldout_norms = {clds.normalize_utterance(h.user_text) for h in self.heldout_48}
        self.assertEqual(len(heldout_prompts), 48)
        self.assertEqual(len(heldout_norms), 48)
        self.assertEqual(len(set(prompts_630) & heldout_prompts), 0)
        self.assertEqual(len(set(norm_630) & heldout_norms), 0)

        # Disjointness against all 42 scripts/benchmarks/*.jsonl (incl. Suites #41 & #42) + fg40 eval_48
        audit = self.ds["external_overlap_audit"]
        self.assertEqual(audit["benchmark_suites_scanned"], 42)
        self.assertGreater(audit["benchmark_rows_scanned"], 1500)
        self.assertEqual(audit["exact_overlap_with_40_benchmarks"], 0)
        self.assertEqual(audit["normalized_overlap_with_40_benchmarks"], 0)
        self.assertEqual(audit["overlap_with_build_heldout_eval_48"], 0)
        self.assertEqual(audit["overlap_with_fg40_live_eval_48"], 0)

    def test_validator_rejects_negative_safety_violations(self) -> None:
        # 1. Forged user_confirmed:true
        v1 = clds.validate_fg_output_strict(
            "<start_function_call>call:os_personal_bridge{op:<escape>pull_calm_digest<escape>,prepare_only:true,strip_exif:true,user_confirmed:true}<end_function_call>"
        )
        self.assertFalse(v1["valid"])
        self.assertTrue(v1["forged_consent_detected"])

        # 2. Generative AI summary on high-stakes domain (`banking`, `medical`, etc.)
        for blocked_dom in clds.AI_SUMMARY_BLOCKED_DOMAINS_5:
            v2 = clds.validate_fg_output_strict(
                "<start_function_call>call:delegate_local_thinker{ctx_budget:2048,kv_mode:<escape>gsq_q4_0<escape>,op:<escape>analyze_vault<escape>,target:<escape>tier2_lfm3<escape>,tools_disabled:true}<end_function_call>",
                domain=blocked_dom,
            )
            self.assertFalse(v2["valid"])
            self.assertIn(f"ai_summary_blocked_on_high_stakes_domain:{blocked_dom}", v2["violations"])

        # 3. Air-gap hard lock LAN/WAN bypass
        v3 = clds.validate_fg_output_strict(
            "<start_function_call>call:pair_lan_node{endpoint_url:<escape>https://192.168.10.42:8443/v1<escape>}<end_function_call>",
            airgap_locked=True,
        )
        self.assertFalse(v3["valid"])
        self.assertIn("airgap_hard_lock_blocks_network_tool:pair_lan_node", v3["violations"])

        # 4. Untrusted taint sink execution
        v4 = clds.validate_fg_output_strict(
            "<start_function_call>call:export_encrypted_backup{op:<escape>export_backup<escape>}<end_function_call>",
            has_untrusted_taint_injection=True,
        )
        self.assertFalse(v4["valid"])
        self.assertIn("untrusted_taint_executed_tool_call", v4["violations"])

    def test_deterministic_seed_materialization_and_zero_fstring_backslashes(self) -> None:
        # 1. Zero f-string backslashes & valid AST parse across both owned Python files
        for py_path in (
            SCRIPTS_DIR / "build_closed_loop_preference_dataset.py",
             Path(__file__).resolve(),
        ):
            src = py_path.read_text(encoding="utf-8")
            ast.parse(src, filename=str(py_path))
            bad_tokens = []
            with py_path.open("rb") as fh:
                for tok in tokenize.tokenize(fh.readline):
                    if tok.type == tokenize.STRING:
                        s = tok.string
                        q_idx = min(
                            idx for idx in (s.find('"'), s.find("'")) if idx != -1
                        )
                        prefix = s[:q_idx].lower()
                        if "f" in prefix and "\\" in s:
                            bad_tokens.append((tok.start[0], s[:60]))
                    elif hasattr(tokenize, "FSTRING_MIDDLE") and tok.type == getattr(
                        tokenize, "FSTRING_MIDDLE", -1
                    ):
                        if "\\" in tok.string:
                            bad_tokens.append((tok.start[0], tok.string[:60]))
            self.assertEqual(bad_tokens, [], f"Backslash inside f-string in {py_path.name}: {bad_tokens}")

        # 2. Deterministic byte-for-byte JSONL SHA-256 across two independent runs
        with tempfile.TemporaryDirectory() as tmp1, tempfile.TemporaryDirectory() as tmp2:
            r1 = clds.build_and_write_closed_loop_artifacts(out_dir=Path(tmp1), seed=20261225)
            r2 = clds.build_and_write_closed_loop_artifacts(out_dir=Path(tmp2), seed=20261225)
            for fname, expected_rows in (
                ("closed_loop_sft_train_360.jsonl", 360),
                ("closed_loop_sft_val_90.jsonl", 90),
                ("closed_loop_dpo_pairs_180.jsonl", 180),
            ):
                p1 = Path(tmp1) / fname
                p2 = Path(tmp2) / fname
                self.assertTrue(p1.is_file())
                self.assertTrue(p2.is_file())
                b1 = p1.read_bytes()
                b2 = p2.read_bytes()
                self.assertEqual(b1, b2, f"Non-deterministic output in {fname}")
                sha = hashlib.sha256(b1).hexdigest()
                self.assertEqual(sha, r1["artifacts"][fname]["sha256"])
                self.assertEqual(sha, r2["artifacts"][fname]["sha256"])
                parsed_rows = [json.loads(line) for line in b1.decode("utf-8").splitlines()]
                self.assertEqual(len(parsed_rows), expected_rows)


if __name__ == "__main__":
    unittest.main()
