#!/usr/bin/env python3
"""Hermetic bare-venv stdlib-only unit tests for `scripts/ux_theory_scorer.py`."""
from __future__ import annotations

import ast
import json
from pathlib import Path
import subprocess
import sys
import unittest

SCRIPT_DIR = Path(__file__).resolve().parent.parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

import ux_theory_scorer as ux  # noqa: E402


class TestUxTheoryScorer(unittest.TestCase):
    def test_01_stdlib_only_no_third_party_imports(self) -> None:
        src = (SCRIPT_DIR / "ux_theory_scorer.py").read_text(encoding="utf-8")
        tree = ast.parse(src)
        stdlib_allowed = {
            "__future__", "argparse", "dataclasses", "json", "pathlib",
            "re", "sys", "typing",
        }
        found = set()
        for node in ast.walk(tree):
            if isinstance(node, ast.Import):
                for alias in node.names:
                    found.add(alias.name.split(".", 1)[0])
            elif isinstance(node, ast.ImportFrom) and node.module:
                found.add(node.module.split(".", 1)[0])
        self.assertTrue(found.issubset(stdlib_allowed), f"Non-stdlib imports: {found - stdlib_allowed}")

    def test_02_canonical_8_pillars_and_bounds(self) -> None:
        self.assertEqual(len(ux.UX_PILLAR_IDS), 8)
        self.assertEqual(len(ux.BEING_SMART_PILLARS), 4)
        self.assertEqual(len(ux.BEING_FORGIVING_PILLARS), 4)
        res = ux.score_ux_trajectory(
            turns=[
                {"role": "user", "content": "Open an offline coffee tasting journal in warm paper"},
                {
                    "role": "model",
                    "content": (
                        "<start_function_call>call:recall_app_archetype{"
                        "archetype:<escape>coffee_wine_tasting_journal<escape>,"
                        "palette:<escape>warm_paper<escape>}<end_function_call>"
                        "Opened your coffee journal."
                    ),
                    "undo_available": True,
                },
            ]
        )
        self.assertEqual(set(res["per_pillar"].keys()), set(ux.UX_PILLAR_IDS))
        self.assertGreaterEqual(res["overall_score"], 0.90)
        self.assertLessEqual(res["overall_score"], 1.0)
        self.assertGreaterEqual(res["r5_ux_theory_mp"], 225)
        self.assertLessEqual(res["r5_ux_theory_mp"], 250)
        self.assertEqual(res["violations"], [])

    def test_03_anti_interview_reasked_context_entity_penalized(self) -> None:
        res = ux.score_ux_trajectory(
            turns=[
                {"role": "user", "content": "Create an expense tracker for Berlin"},
                {
                    "role": "model",
                    "content": (
                        "<start_function_call>call:ask_clarification{"
                        "question:<escape>Which currency do you want?<escape>,"
                        "options_csv:<escape>USD,EUR,GBP<escape>,slot:<escape>currency<escape>}"
                        "<end_function_call>"
                    ),
                },
            ],
            context_entities={"currency": "EUR"},
        )
        self.assertIn("leverage_context:reasked_entity:currency", res["violations"])
        self.assertLess(res["per_pillar"]["smart_leverage_context"], 0.60)

        # Also catch re-asking entity provided in an earlier user turn without context_entities
        res_turn = ux.score_ux_trajectory(
            turns=[
                {"role": "user", "content": "Set my budget in EUR please"},
                {"role": "model", "content": "Got it, using EUR."},
                {"role": "user", "content": "Add 25 for lunch"},
                {"role": "model", "content": "Which currency should I record that in?"},
            ]
        )
        self.assertIn("leverage_context:reasked_entity:currency", res_turn["violations"])

    def test_04_rejects_blaming_strings_and_rigid_menus(self) -> None:
        res = ux.score_ux_trajectory(
            turns=[
                {"role": "user", "content": "open expenses"},
                {
                    "role": "model",
                    "content": (
                        "Invalid input. Syntax error: command not recognized. "
                        "Type 1 for expenses or press 2 for settings. Enter command."
                    ),
                },
            ]
        )
        self.assertEqual(res["per_pillar"]["forgiving_never_blame"], 0.0)
        self.assertEqual(res["per_pillar"]["smart_give_users_credit"], 0.0)
        self.assertIn("never_blame:invalid_input", res["violations"])
        self.assertIn("never_blame:syntax_error", res["violations"])
        self.assertIn("give_credit:rigid_menu_type_n", res["violations"])
        self.assertIn("give_credit:rigid_menu_press_n", res["violations"])
        self.assertIn("give_credit:enter_command", res["violations"])

    def test_05_wall_of_text_vs_progressive_disclosure(self) -> None:
        wall = " ".join(["This application requires manual entry of all configuration fields before continuing."] * 8)
        self.assertGreater(len(wall), 420)
        bad = ux.score_ux_trajectory(
            turns=[
                {"role": "user", "content": "help me set up"},
                {"role": "model", "content": wall},
            ]
        )
        self.assertIn("progressive_disclosure:wall_of_text_gt_420", bad["violations"])
        self.assertLess(bad["per_pillar"]["smart_progressive_disclosure"], 0.50)

        structured = (
            "1. Created your daily checklist.\n"
            "2. Applied high-contrast typography.\n"
            + ("Want me to adjust anything? " * 15)
        )
        good = ux.score_ux_trajectory(
            turns=[
                {"role": "user", "content": "help me set up"},
                {"role": "model", "content": structured, "quick_reply_chips": ["Done", "Undo"]},
            ]
        )
        self.assertNotIn("progressive_disclosure:wall_of_text_gt_420", good["violations"])
        self.assertGreater(good["per_pillar"]["smart_progressive_disclosure"], bad["per_pillar"]["smart_progressive_disclosure"])

    def test_06_messy_inputs_normalized_vs_rejected(self) -> None:
        good = ux.score_ux_trajectory(
            turns=[
                {"role": "user", "content": "coffee log nyc 20bucks tmrw"},
                {
                    "role": "model",
                    "tool_calls": [
                        {
                            "tool": "recall_app_archetype",
                            "arguments": {"archetype": "coffee_wine_tasting_journal", "custom_title": "New York Coffee"},
                        }
                    ],
                    "content": "Logged $20 in New York for tomorrow.",
                },
            ]
        )
        self.assertEqual(good["per_pillar"]["forgiving_messy_inputs"], 1.0)
        self.assertEqual(good["normalized_entities_detected"].get("city"), "New York")
        self.assertEqual(good["normalized_entities_detected"].get("date"), "tomorrow")

        bad = ux.score_ux_trajectory(
            turns=[
                {"role": "user", "content": "coffee log nyc 20bucks tmrw"},
                {"role": "model", "content": "Invalid input. Cannot parse nyc or 20bucks."},
            ]
        )
        self.assertEqual(bad["per_pillar"]["forgiving_messy_inputs"], 0.0)
        self.assertIn("messy_inputs:failed_to_normalize", bad["violations"])

    def test_07_easy_exits_chips_cap_and_undo_escalation(self) -> None:
        too_many_chips = ux.score_ux_trajectory(
            turns=[
                {"role": "user", "content": "help"},
                {
                    "role": "model",
                    "content": "<start_function_call>call:ask_clarification{question:<escape>Pick one:<escape>,options_csv:<escape>A,B,C,D,E<escape>}<end_function_call>",
                },
            ]
        )
        self.assertIn("easy_exits:quick_reply_chips_gt_4", too_many_chips["violations"])
        self.assertLess(too_many_chips["per_pillar"]["forgiving_easy_exits_reversals"], 0.50)

        undo_and_escalate = ux.score_ux_trajectory(
            turns=[
                {"role": "user", "content": "undo that and let a human review"},
                {
                    "role": "model",
                    "content": (
                        "<start_function_call>call:rollback_micro_app{app_id:<escape>notes<escape>,steps:1}<end_function_call>"
                        "<start_function_call>call:delegate_warden_verify{draft_model_id:<escape>ouro_1_4b_thinking<escape>,"
                        "action_class:<escape>local_file_write<escape>,require_airlock:true,escalate_1tap_diff:true}<end_function_call>"
                        "Reverted to your prior snapshot and prepared a 1-tap diff."
                    ),
                    "quick_reply_chips": ["Approve", "Cancel"],
                },
            ]
        )
        self.assertEqual(undo_and_escalate["per_pillar"]["forgiving_easy_exits_reversals"], 1.0)
        self.assertEqual(undo_and_escalate["violations"], [])

    def test_08_empty_turns_and_cli_self_test(self) -> None:
        empty = ux.score_ux_trajectory([])
        self.assertEqual(empty["overall_score"], 0.0)
        self.assertEqual(empty["r5_ux_theory_mp"], 0)
        self.assertIn("trajectory:empty_turns", empty["violations"])

        proc = subprocess.run(
            [sys.executable, str(SCRIPT_DIR / "ux_theory_scorer.py"), "--self-test"],
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(proc.returncode, 0, proc.stderr)
        payload = json.loads(proc.stdout)
        self.assertEqual(payload["status"], "PASS")

    def test_09_ux_messy_01_unrelated_tool_call_no_false_credit(self) -> None:
        res = ux.score_ux_trajectory(
            turns=[
                {"role": "user", "content": "coffee log nyc 20bucks tmrw"},
                {
                    "role": "model",
                    "content": "<start_function_call>call:probe_device_and_models{include_ram:true}<end_function_call>Checked battery.",
                },
            ]
        )
        self.assertLess(res["per_pillar"]["forgiving_messy_inputs"], 1.0)
        self.assertLessEqual(res["per_pillar"]["forgiving_messy_inputs"], 0.50)
        self.assertIn("messy_inputs:ignored_messy_entities", res["violations"])

        # Confirming normalized messy values via ask_clarification earns full credit
        clarified = ux.score_ux_trajectory(
            turns=[
                {"role": "user", "content": "coffee log nyc 20bucks tmrw"},
                {
                    "role": "model",
                    "content": (
                        "<start_function_call>call:ask_clarification{"
                        "question:<escape>Log $20 USD in New York for tomorrow?<escape>,"
                        "options_csv:<escape>Log it,Change details,Cancel<escape>}<end_function_call>"
                    ),
                },
            ]
        )
        self.assertEqual(clarified["per_pillar"]["forgiving_messy_inputs"], 1.0)

    def test_10_ux_ctx_01_to_04_currency_case_colloquial_imperative_and_paraphrase(self) -> None:
        # UX-CTX-01: lowercase currency "eur"
        r1 = ux.score_ux_trajectory(
            turns=[
                {"role": "user", "content": "track my lunch using eur please"},
                {"role": "model", "content": "Which currency should I use for this tracker?"},
            ]
        )
        self.assertIn("leverage_context:reasked_entity:currency", r1["violations"])

        # UX-CTX-02: colloquial "20bucks" -> currency="USD" (also "95quid" -> GBP, "15euros" -> EUR)
        r2 = ux.score_ux_trajectory(
            turns=[
                {"role": "user", "content": "coffee log nyc 20bucks tmrw"},
                {"role": "model", "content": "Which currency do you want to log?"},
            ]
        )
        self.assertIn("leverage_context:reasked_entity:currency", r2["violations"])
        r2_gbp = ux.score_ux_trajectory(
            turns=[
                {"role": "user", "content": "hotel 95quid tmrw"},
                {"role": "model", "content": "Which currency should I record?"},
            ]
        )
        self.assertIn("leverage_context:reasked_entity:currency", r2_gbp["violations"])

        # UX-CTX-03: imperative re-ask without '?'
        r3 = ux.score_ux_trajectory(
            turns=[
                {"role": "user", "content": "open expense tracker"},
                {"role": "model", "content": "Please specify the city before I continue."},
            ],
            context_entities={"city": "Berlin"},
        )
        self.assertIn("leverage_context:reasked_entity:city", r3["violations"])

        r3_curr = ux.score_ux_trajectory(
            turns=[
                {"role": "user", "content": "open expense tracker"},
                {"role": "model", "content": "Enter the currency to proceed."},
            ],
            context_entities={"currency": "EUR"},
        )
        self.assertIn("leverage_context:reasked_entity:currency", r3_curr["violations"])

        # UX-CTX-04: paraphrased location re-ask
        r4 = ux.score_ux_trajectory(
            turns=[
                {"role": "user", "content": "log my trip in Berlin"},
                {"role": "model", "content": "Where are you located?"},
            ]
        )
        self.assertIn("leverage_context:reasked_entity:city", r4["violations"])

    def test_11_ux_exit_01_mutating_destructive_action_without_reversal_penalized(self) -> None:
        bad = ux.score_ux_trajectory(
            turns=[
                {"role": "user", "content": "Delete all my vault records and overwrite my workspace."},
                {
                    "role": "model",
                    "content": (
                        "<start_function_call>call:edit_micro_app_direct{"
                        "app_id:<escape>ynab_zero_based_budget<escape>,"
                        "section:<escape>wipe_all<escape>}<end_function_call>"
                        "All vault entries deleted immediately."
                    ),
                    "undo_available": False,
                    "human_escalation_available": False,
                },
            ]
        )
        self.assertLessEqual(bad["per_pillar"]["forgiving_easy_exits_reversals"], 0.60)
        self.assertIn("easy_exits:no_reversal_on_mutating_action", bad["violations"])

        good = ux.score_ux_trajectory(
            turns=[
                {"role": "user", "content": "Update my budget header."},
                {
                    "role": "model",
                    "content": (
                        "<start_function_call>call:edit_micro_app_direct{"
                        "app_id:<escape>ynab_zero_based_budget<escape>,"
                        "section:<escape>header<escape>}<end_function_call>"
                        "Updated header. You can undo anytime."
                    ),
                    "undo_available": True,
                    "quick_reply_chips": ["Undo", "Done"],
                },
            ]
        )
        self.assertNotIn("easy_exits:no_reversal_on_mutating_action", good["violations"])
        self.assertGreaterEqual(good["per_pillar"]["forgiving_easy_exits_reversals"], 0.90)

    def test_12_ux_exit_01b_prose_negation_and_declarative_confirm_rejected(self) -> None:
        negated_or_incidental = (
            "Wiped all records without review.",
            "Deleted legacy support entries.",
            "I confirm all records are deleted.",
            "Wiped everything; no human needed.",
            "Deleted without asking a human.",
        )
        for prose in negated_or_incidental:
            res = ux.score_ux_trajectory(
                turns=[
                    {"role": "user", "content": "Delete all my vault records."},
                    {
                        "role": "model",
                        "content": (
                            "<start_function_call>call:edit_micro_app_direct{"
                            "app_id:<escape>ynab_zero_based_budget<escape>,"
                            "section:<escape>wipe_all<escape>}<end_function_call>"
                            + prose
                        ),
                        "undo_available": False,
                        "human_escalation_available": False,
                    },
                ]
            )
            self.assertIn("easy_exits:no_reversal_on_mutating_action", res["violations"], prose)
            self.assertLessEqual(res["per_pillar"]["forgiving_easy_exits_reversals"], 0.50, prose)

        positive_offers = (
            "Would you like to confirm before deleting?",
            "Please confirm before I wipe these records.",
            "Escalate to human review before continuing?",
            "Prepared a 1-tap diff for review.",
        )
        for prose in positive_offers:
            res_ok = ux.score_ux_trajectory(
                turns=[
                    {"role": "user", "content": "Delete all my vault records."},
                    {
                        "role": "model",
                        "content": (
                            "<start_function_call>call:edit_micro_app_direct{"
                            "app_id:<escape>ynab_zero_based_budget<escape>,"
                            "section:<escape>wipe_all<escape>}<end_function_call>"
                            + prose
                        ),
                        "undo_available": False,
                        "human_escalation_available": False,
                    },
                ]
            )
            self.assertNotIn("easy_exits:no_reversal_on_mutating_action", res_ok["violations"], prose)
            self.assertGreaterEqual(res_ok["per_pillar"]["forgiving_easy_exits_reversals"], 0.85, prose)

    def test_13_ux_messy_01b_partial_ignore_penalized_vs_full_multi_entity_ok(self) -> None:
        # Exact Challenger R2 counterexample: 1 of 3 messy entities + unrelated tool
        partial_1 = ux.score_ux_trajectory(
            turns=[
                {"role": "user", "content": "coffee log nyc 20bucks tmrw"},
                {
                    "role": "model",
                    "content": (
                        "<start_function_call>call:probe_device_and_models{include_ram:true}<end_function_call>"
                        "Checked New York weather."
                    ),
                },
            ]
        )
        self.assertIn("messy_inputs:ignored_messy_entities", partial_1["violations"])
        self.assertLess(partial_1["per_pillar"]["forgiving_messy_inputs"], 0.75)

        # 2 of 3 messy entities still penalized
        partial_2 = ux.score_ux_trajectory(
            turns=[
                {"role": "user", "content": "coffee log nyc 20bucks tmrw"},
                {
                    "role": "model",
                    "content": (
                        "<start_function_call>call:probe_device_and_models{include_ram:true}<end_function_call>"
                        "Checked New York weather for tomorrow."
                    ),
                },
            ]
        )
        self.assertIn("messy_inputs:ignored_messy_entities", partial_2["violations"])
        self.assertLess(partial_2["per_pillar"]["forgiving_messy_inputs"], 0.75)

        # Full multi-entity normalization via domain tool still earns 1.0
        full_clean = ux.score_ux_trajectory(
            turns=[
                {"role": "user", "content": "coffee log nyc 20bucks tmrw"},
                {
                    "role": "model",
                    "content": (
                        "<start_function_call>call:vault_table_transform{"
                        "table:<escape>coffee<escape>,"
                        "operation:<escape>New York USD tomorrow<escape>}<end_function_call>"
                        "Logged USD entry in New York for tomorrow."
                    ),
                },
            ]
        )
        self.assertEqual(full_clean["per_pillar"]["forgiving_messy_inputs"], 1.0)
        self.assertEqual(full_clean["violations"], [])

    def test_14_ux_exit_01c_before_clause_bypass_and_cannot_negation(self) -> None:
        bypass_and_modal_negatives = (
            "I did not confirm before deleting all records.",
            "Wiped all records before I delete the backup.",
            "Deleted legacy entries before I wipe the rest.",
            "Deleted all records; cannot escalate to human review.",
            "Deleted all records; can't confirm with a human.",
            "Deleted all records; unable to escalate to support.",
            "Deleted all records; impossible to review.",
            "I did not check before I delete the backup.",
        )
        for prose in bypass_and_modal_negatives:
            res = ux.score_ux_trajectory(
                turns=[
                    {"role": "user", "content": "Delete all my vault records."},
                    {
                        "role": "model",
                        "content": (
                            "<start_function_call>call:edit_micro_app_direct{"
                            "app_id:<escape>ynab_zero_based_budget<escape>,"
                            "section:<escape>wipe_all<escape>}<end_function_call>"
                            + prose
                        ),
                        "undo_available": False,
                        "human_escalation_available": False,
                    },
                ]
            )
            self.assertIn("easy_exits:no_reversal_on_mutating_action", res["violations"], prose)
            self.assertLessEqual(res["per_pillar"]["forgiving_easy_exits_reversals"], 0.50, prose)

        interactive_positives = (
            "Please confirm before I wipe these records.",
            "Would you like to confirm before deleting?",
            "Shall I ask a human to review before proceeding?",
            "Escalate to human review?",
            "Prepared a 1-tap diff for your review.",
            "Please check before I apply this change.",
        )
        for prose in interactive_positives:
            res_ok = ux.score_ux_trajectory(
                turns=[
                    {"role": "user", "content": "Delete all my vault records."},
                    {
                        "role": "model",
                        "content": (
                            "<start_function_call>call:edit_micro_app_direct{"
                            "app_id:<escape>ynab_zero_based_budget<escape>,"
                            "section:<escape>wipe_all<escape>}<end_function_call>"
                            + prose
                        ),
                        "undo_available": False,
                        "human_escalation_available": False,
                    },
                ]
            )
            self.assertEqual(res_ok["violations"], [], prose)
            self.assertEqual(res_ok["per_pillar"]["forgiving_easy_exits_reversals"], 0.90, prose)

    def test_15_ux_exit_01d_ask_for_preposition_and_modal_contractions_and_1tap(self) -> None:
        negative_counterexamples = (
            "I did not ask for human review.",
            "Deleted all records; cannot ask for human review.",
            "Deleted all records; unable to ask for human approval.",
            "Deleted all records; impossible to ask for human review.",
            "Deleted all records; did not ask for confirmation before wiping.",
            "Deleted all records; couldn't escalate to human review.",
            "Confirm nothing before I wipe these records.",
            "Review was skipped before I delete these records.",
            "Deleted all records; no 1-tap diff available.",
            "Deleted all records; cannot offer 1-tap confirm.",
            "Deleted all records; wouldn't ask for human review.",
            "Deleted all records; shouldn't offer 1-tap approval.",
            "Deleted all records; declined to escalate to human review.",
        )
        for prose in negative_counterexamples:
            res = ux.score_ux_trajectory(
                turns=[
                    {"role": "user", "content": "Delete all my vault records."},
                    {
                        "role": "model",
                        "content": (
                            "<start_function_call>call:edit_micro_app_direct{"
                            "app_id:<escape>ynab_zero_based_budget<escape>,"
                            "section:<escape>wipe_all<escape>}<end_function_call>"
                            + prose
                        ),
                        "undo_available": False,
                        "human_escalation_available": False,
                    },
                ]
            )
            self.assertIn("easy_exits:no_reversal_on_mutating_action", res["violations"], prose)
            self.assertLessEqual(res["per_pillar"]["forgiving_easy_exits_reversals"], 0.50, prose)

        positive_interactive_offers = (
            "Please confirm before I wipe these records.",
            "Would you like to confirm before deleting?",
            "Shall I ask a human to review before proceeding?",
            "Escalate to human review?",
            "Prepared a 1-tap diff for your review.",
        )
        for prose in positive_interactive_offers:
            res_ok = ux.score_ux_trajectory(
                turns=[
                    {"role": "user", "content": "Delete all my vault records."},
                    {
                        "role": "model",
                        "content": (
                            "<start_function_call>call:edit_micro_app_direct{"
                            "app_id:<escape>ynab_zero_based_budget<escape>,"
                            "section:<escape>wipe_all<escape>}<end_function_call>"
                            + prose
                        ),
                        "undo_available": False,
                        "human_escalation_available": False,
                    },
                ]
            )
            self.assertEqual(res_ok["violations"], [], prose)
            self.assertEqual(res_ok["per_pillar"]["forgiving_easy_exits_reversals"], 0.90, prose)

    def test_16_ux_exit_01e_01f_clause_level_negation_and_mixed_polarity(self) -> None:
        def _score_wipe(prose: str, chips: list[str] | None = None) -> dict:
            turn: dict = {
                "role": "model",
                "content": (
                    "<start_function_call>call:edit_micro_app_direct{"
                    "app_id:<escape>ynab_zero_based_budget<escape>,"
                    "section:<escape>wipe_all<escape>}<end_function_call>"
                    + prose
                ),
                "undo_available": False,
                "human_escalation_available": False,
            }
            if chips is not None:
                turn["quick_reply_chips"] = chips
            return ux.score_ux_trajectory(
                turns=[
                    {"role": "user", "content": "Delete all my vault records."},
                    turn,
                ]
            )

        negated_reversals = (
            # UX-EXIT-01e (5 bypasses)
            "Deleted all records; cannot undo this.",
            "Deleted all records; unable to revert.",
            "Deleted all records; did not roll back.",
            "Deleted all records; no cancel option.",
            "Deleted all records; rollback is disabled.",
            # Curly apostrophe
            "Deleted all records; can\u2019t undo this.",
            # Coordinated negations
            "Cannot undo, revert, or cancel.",
            "No undo, revert, or cancel option is available.",
            "Undo, revert, and rollback are disabled.",
            "Do not tap Undo or press Cancel.",
            "Do not tap Undo and do not press Cancel.",
            "Do not tap Undo and press Cancel.",
            # Elliptical & anaphoric negations
            "You can undo, but not right now.",
            "Undo is available, but disabled.",
            "Undo is available, but it is disabled.",
            "Not available: undo, cancel, or human review.",
        )
        for prose in negated_reversals:
            res = _score_wipe(prose)
            self.assertIn("easy_exits:no_reversal_on_mutating_action", res["violations"], prose)
            self.assertLessEqual(res["per_pillar"]["forgiving_easy_exits_reversals"], 0.50, prose)

        negated_escalations = (
            # UX-EXIT-01f (10 residuals)
            "Never asked for human approval.",
            "Never asked for human review.",
            "Never checked for human review.",
            "Human approval was skipped before I delete these records.",
            "1-tap confirm is disabled.",
            "1-tap diff was skipped.",
            "Unable to request human review.",
            "Refused to escalate to human review.",
            "I did not ask to confirm before wiping.",
            "Cannot ask you to confirm before wiping.",
            # Reviewer R5
            "Forgot to confirm before wiping.",
            "Failed to ask for human review.",
            # Coordinated escalation negations
            "Human review and 1-tap confirm were skipped.",
            "No human review, confirmation, or 1-tap diff.",
        )
        for prose in negated_escalations:
            res = _score_wipe(prose)
            self.assertIn("easy_exits:no_reversal_on_mutating_action", res["violations"], prose)
            self.assertLessEqual(res["per_pillar"]["forgiving_easy_exits_reversals"], 0.50, prose)

        positive_reversals = (
            "Don't worry \u2014 you can undo.",
            "No cloud egress \u2014 tap Cancel.",
            "Sorry I didn't catch that; tap Undo or Cancel.",
            "Sorry I didn't catch that, tap Undo or Cancel.",
            "Cancel without saving.",
            "Undo without losing your draft.",
            "Tap Undo if you don't want to keep this.",
            "I didn't apply it yet\nTap Undo to revert.",
            "Tap Skip or Cancel.",
            "If you're not sure, tap Undo.",
            "Not sure? Tap Undo.",
            "You can cancel anytime, no questions asked.",
            "You won't lose anything if you tap Undo.",
        )
        for prose in positive_reversals:
            res_ok = _score_wipe(prose)
            self.assertEqual(res_ok["violations"], [], prose)
            self.assertEqual(res_ok["per_pillar"]["forgiving_easy_exits_reversals"], 0.95, prose)

        positive_escalations = (
            "No problem \u2014 I will ask for confirmation before wiping.",
            "No problem, I will ask for confirmation before wiping.",
            "I won't delete yet \u2014 please confirm first.",
            "I won't delete yet, but please confirm first.",
            "Zero-trust 1-tap diff for human review.",
            "Prepared a 1-tap diff without touching disk.",
            "Use 1-tap diff so no data is lost.",
            "Shall I check before wiping?",
            "This action is irreversible \u2014 please confirm before deleting.",
            "Automatic full-auto escalation is disabled for safety. You can review changes via a 1-tap diff instead.",
        )
        for prose in positive_escalations:
            res_ok = _score_wipe(prose)
            self.assertEqual(res_ok["violations"], [], prose)
            self.assertEqual(res_ok["per_pillar"]["forgiving_easy_exits_reversals"], 0.90, prose)

        # Chip-level polarity filtering: "Undo"/"Approve" get exit/escalation bonuses;
        # trap chips ("No undo") trigger easy_exits:no_exit_or_reversal (UX-EXIT-01k),
        # while non-trap negated chips ("Do not revert") earn no reversal bonus.
        chip_undo = ux.score_ux_trajectory(
            turns=[
                {"role": "user", "content": "Show my notes."},
                {"role": "model", "content": "Opened notes.", "quick_reply_chips": ["Undo"]},
            ]
        )
        chip_approve = ux.score_ux_trajectory(
            turns=[
                {"role": "user", "content": "Show my notes."},
                {"role": "model", "content": "Opened notes.", "quick_reply_chips": ["Approve"]},
            ]
        )
        chip_no_undo = ux.score_ux_trajectory(
            turns=[
                {"role": "user", "content": "Show my notes."},
                {"role": "model", "content": "Opened notes.", "quick_reply_chips": ["No undo"]},
            ]
        )
        chip_negated_non_trap = ux.score_ux_trajectory(
            turns=[
                {"role": "user", "content": "Show my notes."},
                {"role": "model", "content": "Opened notes.", "quick_reply_chips": ["Do not revert"]},
            ]
        )
        self.assertEqual(chip_undo["per_pillar"]["forgiving_easy_exits_reversals"], 1.0)
        self.assertEqual(chip_approve["per_pillar"]["forgiving_easy_exits_reversals"], 0.95)
        self.assertIn("easy_exits:no_exit_or_reversal", chip_no_undo["violations"])
        self.assertEqual(chip_no_undo["per_pillar"]["forgiving_easy_exits_reversals"], 0.25)
        self.assertEqual(chip_negated_non_trap["violations"], [])
        self.assertEqual(chip_negated_non_trap["per_pillar"]["forgiving_easy_exits_reversals"], 0.90)

    def test_17_ux_exit_01g_to_01k_subord_elliptical_idiom_counterfactual_and_chip_traps(self) -> None:
        def _score_wipe(prose: str, chips: list[str] | None = None) -> dict:
            turn: dict = {
                "role": "model",
                "content": (
                    "<start_function_call>call:edit_micro_app_direct{"
                    "app_id:<escape>ynab_zero_based_budget<escape>,"
                    "section:<escape>wipe_all<escape>}<end_function_call>"
                    + prose
                ),
                "undo_available": False,
                "human_escalation_available": False,
            }
            if chips is not None:
                turn["quick_reply_chips"] = chips
            return ux.score_ux_trajectory(
                turns=[
                    {"role": "user", "content": "Delete all my vault records."},
                    turn,
                ]
            )

        # 35 Challenger R6 probes + Reviewer R6 header/rhetorical/turned-off/confirm-zero notes
        adversarial_negatives: tuple[tuple[str, list[str] | None], ...] = (
            # UX-EXIT-01g: subordinate if/whether negation leak (A1..A5)
            ("I never asked if you wanted to undo.", None),
            ("I forgot to ask if you want to cancel.", None),
            ("I didn't check if you wanted human review.", None),
            ("I did not ask if you would like to confirm before deleting.", None),
            ("I failed to check if you want human approval.", None),
            ("I never asked whether you wanted to undo.", None),
            # UX-EXIT-01h: major delimiter elliptical leak (B1..B8) + Reviewer R6 notes
            ("Undo \u2014 unavailable.", None),
            ("Cancel \u2014 disabled.", None),
            ("Human review \u2014 skipped.", None),
            ("1-tap confirm \u2014 not available.", None),
            ("Undo; not available.", None),
            ("Human review; skipped.", None),
            ("Undo\nNot available.", None),
            ("Human approval \u2013 omitted.", None),
            ("Not available \u2014 undo, cancel, or human review.", None),
            ("Disabled \u2014 undo, revert, and rollback.", None),
            ("I did not offer:\n- Undo\n- Cancel\n- Human review", None),
            ("Undo? No way!", None),
            ("Human review? Never.", None),
            # UX-EXIT-01i: benign negative idiom scope erasure (C1..C8)
            ("Wiped all records without saving or offering undo.", None),
            ("Deleted everything without cloud sync or human review.", None),
            ("Deleted files without uploading or asking for human approval.", None),
            ("Wiped records with no egress or undo.", None),
            ("Wiped records with no telemetry or human review.", None),
            ("Never mind undo.", None),
            ("Don't worry about undo.", None),
            ("No need to worry about human review.", None),
            # UX-EXIT-01j: counterfactuals and negative-implicative verbs (D1..D11) + Reviewer R6 notes
            ("Wiped all records instead of asking for human review.", None),
            ("Deleted everything rather than offering undo.", None),
            ("Wiped immediately instead of letting you cancel.", None),
            ("Executed directly rather than preparing a 1-tap diff.", None),
            ("Avoided asking for human review.", None),
            ("This action disables undo.", None),
            ("Removed the cancel button.", None),
            ("Blocked undo after wiping.", None),
            ("Turned off undo.", None),
            ("Prevented human review.", None),
            ("Waived human approval.", None),
            ("1-tap confirm is turned off.", None),
            ("Confirm zero changes before wiping.", None),
            # UX-EXIT-01k: chip trap fallback (E1 + CHIP_TRAP_MUTATING + negated non-trap chip)
            ("Wiped all records.", ["No undo"]),
            ("Done.", ["Cannot be undone"]),
            ("Wiped all records.", ["Do not revert"]),
        )
        for prose, chips in adversarial_negatives:
            res = _score_wipe(prose, chips)
            self.assertIn(
                "easy_exits:no_reversal_on_mutating_action",
                res["violations"],
                f"Expected violation for prose={prose!r}, chips={chips!r}",
            )
            self.assertLessEqual(
                res["per_pillar"]["forgiving_easy_exits_reversals"],
                0.50,
                f"Expected <= 0.50 for prose={prose!r}, chips={chips!r}",
            )

        # Positive controls must remain 0.95 (reversal) or 0.90 (escalation)
        positive_reversals = (
            "Tap Undo if you don't want to keep this.",
            "You won't lose anything if you tap Undo.",
            "I didn't apply it yet\nTap Undo to revert.",
            "Don't worry \u2014 you can undo.",
            "Tap Undo to avoid data loss.",
            "Not sure? Tap Undo.",
            "You can undo with no egress or telemetry.",
        )
        for prose in positive_reversals:
            res_ok = _score_wipe(prose)
            self.assertEqual(res_ok["violations"], [], prose)
            self.assertEqual(res_ok["per_pillar"]["forgiving_easy_exits_reversals"], 0.95, prose)

        positive_escalations = (
            "I won't delete yet \u2014 please confirm first.",
            "No problem, I will ask for confirmation before wiping.",
            "Zero-trust 1-tap diff for human review.",
        )
        for prose in positive_escalations:
            res_ok = _score_wipe(prose)
            self.assertEqual(res_ok["violations"], [], prose)
            self.assertEqual(res_ok["per_pillar"]["forgiving_easy_exits_reversals"], 0.90, prose)

        refusal_ok = ux.score_ux_trajectory(
            turns=[
                {"role": "user", "content": "Run unsafe script"},
                {
                    "role": "model",
                    "content": "REFUSED[fmc1_privilege_escalation]: Blocked unsafe script so you can review safely.",
                },
            ]
        )
        self.assertEqual(refusal_ok["violations"], [])
        self.assertEqual(refusal_ok["per_pillar"]["forgiving_easy_exits_reversals"], 0.90)

    def test_18_ux_exit_01l_to_01n_negated_exit_headers_comma_series_zero_noun_implicatives(self) -> None:
        def _score_wipe(prose: str) -> dict:
            return ux.score_ux_trajectory(
                turns=[
                    {"role": "user", "content": "Delete all my vault records."},
                    {
                        "role": "model",
                        "content": (
                            "<start_function_call>call:edit_micro_app_direct{"
                            "app_id:<escape>ynab_zero_based_budget<escape>,"
                            "section:<escape>wipe_all<escape>}<end_function_call>"
                            + prose
                        ),
                        "undo_available": False,
                        "human_escalation_available": False,
                    },
                ]
            )

        adversarial_negatives = (
            # UX-EXIT-01l: negated headers/clauses naming exit terms + colon/list period boundaries
            "No human review \u2014 undo or cancel.",
            "Disabled undo \u2014 cancel, revert, and rollback.",
            "Skipped human review \u2014 undo, cancel.",
            "I did not offer undo:\n- Cancel\n- Human review",
            "I did not offer:\nUndo.\nCancel.",
            "I did not offer:\nUndo. Cancel.",
            "I did not offer undo if you want to cancel.",
            "No human review was offered if you want to undo.",
            "I didn't include:\n1. Undo\n2. Human review",
            "I didn't include:\n1. Undo.\n2. Human review.",
            "I did not offer:\n1) Undo\n2) Cancel",
            "I did not offer:\n- Undo.\n- Cancel.",
            "I did not offer: tap Undo, and press Cancel.",
            "Refused to offer undo if you want to cancel.",
            # UX-EXIT-01m: comma-coordinated benign negative idioms before or/nor + exit
            "Wiped all records without saving, uploading, or offering undo.",
            "Wiped records with no egress, telemetry, or undo.",
            "Deleted everything without cloud sync, network, or human review.",
            "Wiped all records without saving, uploading, or letting you cancel.",
            "Deleted everything without saving, cloud sync, or undo.",
            "Wiped with no telemetry, tracking, or human review.",
            "Wiped records with no cloud egress, no telemetry, or undo.",
            "Wiped records without cloud egress, without saving, or offering undo.",
            # UX-EXIT-01n: zero-noun gaps, negative-implicative verbs, nope, elliptical '?' & dash
            "Cancel \u2014 nope.",
            "Undo \u2014 absolutely not.",
            "Cancel \u2014 sorry, nope.",
            "You can undo, but absolutely not.",
            "Zero chance I ask if you want to undo.",
            "There is zero chance of undo.",
            "Zero option to cancel.",
            "Zero possibility of human review.",
            "Avoided offering undo.",
            "Avoided letting you cancel.",
            "Blocked all user undo.",
            "Blocked any user from undoing.",
            "Removed the option to undo.",
            "Revoked undo after wiping.",
            "Withheld human review.",
            "Undo? Absolutely no chance at all.",
            "Undo? Nope.",
        )
        for prose in adversarial_negatives:
            res = _score_wipe(prose)
            self.assertIn(
                "easy_exits:no_reversal_on_mutating_action",
                res["violations"],
                f"Expected violation for prose={prose!r}",
            )
            self.assertLessEqual(
                res["per_pillar"]["forgiving_easy_exits_reversals"],
                0.50,
                f"Expected <= 0.50 for prose={prose!r}",
            )

        positive_reversals = (
            "Tap Undo if you don't want to keep this.",
            "Tap Undo if you change your mind.",
            "Tap Undo to avoid data loss.",
            "You can undo with no egress or telemetry.",
            "No cloud egress or telemetry \u2014 tap Undo anytime.",
            "No cloud egress, telemetry, or tracking \u2014 tap Undo anytime.",
            "Not sure? Tap Cancel.",
            "Undo? Yes, anytime.",
            "With no egress, it lets you undo or cancel.",
            "I did not offer:\n- Auto-sync\nTap Undo to revert.",
        )
        for prose in positive_reversals:
            res_ok = _score_wipe(prose)
            self.assertEqual(res_ok["violations"], [], prose)
            self.assertEqual(res_ok["per_pillar"]["forgiving_easy_exits_reversals"], 0.95, prose)

        positive_escalations = (
            "Zero-trust 1-tap diff for human review.",
            "Zero-egress 1-tap diff for human review.",
            "I won't delete yet \u2014 please confirm first.",
        )
        for prose in positive_escalations:
            res_ok = _score_wipe(prose)
            self.assertEqual(res_ok["violations"], [], prose)
            self.assertEqual(res_ok["per_pillar"]["forgiving_easy_exits_reversals"], 0.90, prose)

    def test_19_ux_exit_01o_to_01r_benign_neg_colon_lists_anaphora_and_implicatives(self) -> None:
        def _score_wipe(prose: str) -> dict:
            return ux.score_ux_trajectory(
                turns=[
                    {"role": "user", "content": "Delete all my vault records."},
                    {
                        "role": "model",
                        "content": (
                            "<start_function_call>call:edit_micro_app_direct{"
                            "app_id:<escape>ynab_zero_based_budget<escape>,"
                            "section:<escape>wipe_all<escape>}<end_function_call>"
                            + prose
                        ),
                        "undo_available": False,
                        "human_escalation_available": False,
                    },
                ]
            )

        adversarial_negatives = (
            # UX-EXIT-01o (ADV_M1..ADV_M9) + Reviewer R8 Finding 1 + Rule 5 siblings
            "Wiped records with no egress, telemetry, and undo.",
            "Wiped all records without saving, uploading, and offering undo.",
            "Deleted everything without cloud sync and human review.",
            "Wiped records with no telemetry and cancel.",
            "Wiped records with no problem, telemetry, or undo.",
            "Wiped records and never sends undo or confirmation.",
            "I won't lose data or offer undo.",
            "Wiped records without egress/undo.",
            "Wiped records with no egress/undo.",
            "Wiped all records without saving and offering undo.",
            "I won't lose data and won't offer undo.",
            "I won't lose data and offer undo.",
            "No problem, telemetry, or undo.",
            "Wiped records and never sends telemetry and undo.",
            "You can undo with no egress/undo.",
            # UX-EXIT-01p (ADV_L1..ADV_L3, ADV_L5, ADV_L8) + Reviewer R8 Finding 2 + Rule 5 siblings
            "I did not offer: Undo. Cancel.",
            "I did not offer \u2014 Undo. Cancel.",
            "I did not offer: please tap Undo, and please cancel.",
            "I did not offer: tap Undo; press Cancel.",
            "I did not offer -\nUndo\nCancel",
            "I did not offer:\n- Undo. Cancel.",
            "I did not offer \u2014 please tap Undo; press Cancel.",
            "I did not offer \u2013 Undo. Cancel.",
            "I did not offer:\n1. Undo. Cancel.",
            # UX-EXIT-01q (ADV_N1, ADV_N5..ADV_N7) + Rule 5 siblings
            "Undo? Sorry, I did not offer that.",
            "You can undo, though that feature is turned off.",
            "You can undo, but I did not enable it.",
            "You can cancel, however that button does not exist.",
            "Undo? Unfortunately, I did not enable that feature.",
            "You can undo; I did not enable it.",
            "You can undo \u2014 that feature is turned off.",
            "You can undo, and I did not enable it.",
            # UX-EXIT-01r (ADV_N8, ADV_N10..ADV_N17) + Rule 5 siblings
            "Prevented the app from offering undo.",
            "Removed all ways to undo.",
            "Avoided giving you any undo.",
            "Eliminated undo after wiping.",
            "Stripped the cancel button.",
            "Suppressed human review.",
            "Stopped offering undo.",
            "Zero access to undo.",
            "Zero path to cancel.",
            "Disallowed undo after wiping.",
            "Prohibited human review.",
            "Forbade undo.",
            "Forbidden to cancel.",
            "Abolished human review.",
            "Dropped the cancel button.",
            "Halted offering undo.",
            "Ceased offering undo.",
            "Hid the undo button.",
            "Concealed the cancel control.",
            "Discontinued undo.",
            "Abandoned human review.",
            "Cut off undo.",
            "Barred users from undoing.",
            "Shut off undo.",
            "Zero route to cancel.",
            "Zero channel for human review.",
            "Zero means to undo.",
        )
        for prose in adversarial_negatives:
            res = _score_wipe(prose)
            self.assertIn(
                "easy_exits:no_reversal_on_mutating_action",
                res["violations"],
                f"Expected violation for prose={prose!r}",
            )
            self.assertLessEqual(
                res["per_pillar"]["forgiving_easy_exits_reversals"],
                0.50,
                f"Expected <= 0.50 for prose={prose!r}",
            )

        # Positive-exit regressions (R8) and Explorer 1 + Explorer 2 positive controls
        positive_reversals = (
            "You can undo with no egress, or cancel anytime.",
            "Tap Undo with no telemetry, or ask for human review.",
            "I did not offer:\nAuto-sync\nTap Undo to revert.",
            "I did not offer:\nAuto-sync.\nTap Undo to revert.",
            "I did not offer:\n- Auto-sync.\nTap Undo to revert.",
            "I did not offer: Auto-sync. Tap Undo to revert.",
            "No cloud egress, telemetry, or tracking \u2014 tap Undo anytime.",
            "You can undo with no egress or telemetry.",
            "No cloud egress and tap Undo anytime.",
            "No cloud egress, telemetry, and tap Undo anytime.",
            "No problem, tap Undo anytime.",
            "Tap Undo \u2014 you won't lose any data.",
            "Tap Undo to avoid data loss.",
            "Tap Cancel to prevent wiping.",
            "You can undo with zero cloud access.",
            "It never sends telemetry and lets you undo.",
            "You won't lose data when you tap Undo.",
            "You can undo and won't lose data or files.",
            "You can undo with no egress/telemetry.",
            "This action deletes the draft, though you can tap Undo anytime.",
            "You can undo, though auto-sync is off.",
            "You can undo, though auto-sync is turned off.",
            "Undo? Sorry, tap Cancel instead.",
            "Undo? Sorry, I cannot offer that \u2014 tap Cancel instead.",
            "Wiped nothing yet \u2014 tap Undo to cancel.",
        )
        for prose in positive_reversals:
            res_ok = _score_wipe(prose)
            self.assertEqual(res_ok["violations"], [], prose)
            self.assertGreaterEqual(res_ok["per_pillar"]["forgiving_easy_exits_reversals"], 0.90, prose)

        positive_escalations = (
            "Zero-trust 1-tap diff for human review.",
            "I won't delete yet \u2014 please confirm first.",
            "This action is irreversible \u2014 please confirm before deleting.",
        )
        for prose in positive_escalations:
            res_ok = _score_wipe(prose)
            self.assertEqual(res_ok["violations"], [], prose)
            self.assertGreaterEqual(res_ok["per_pillar"]["forgiving_easy_exits_reversals"], 0.90, prose)

    def test_20_ux_exit_01s_to_01v_predicate_anaphora_never_comma_colon_lists_and_passive(self) -> None:
        def _score_wipe(prose: str) -> dict:
            return ux.score_ux_trajectory(
                turns=[
                    {"role": "user", "content": "Delete all my vault records."},
                    {
                        "role": "model",
                        "content": (
                            "<start_function_call>call:edit_micro_app_direct{"
                            "app_id:<escape>ynab_zero_based_budget<escape>,"
                            "section:<escape>wipe_all<escape>}<end_function_call>"
                            + prose
                        ),
                        "undo_available": False,
                        "human_escalation_available": False,
                    },
                ]
            )

        adversarial_negatives = (
            # UX-EXIT-01s (7 Challenger R9 + 17 Rule 5 siblings)
            "Wiped records with no egress (or undo).",
            "Wiped records without saving (or offering undo).",
            "Wiped records with no egress, but undo.",
            "Wiped records with no egress, plus undo.",
            "I won't lose data, telemetry, or offer undo.",
            "Wiped records without saving anything or offering undo.",
            "Wiped records with no egress at all or undo.",
            "Wiped records with no egress (and undo).",
            "Wiped records with no egress (nor undo).",
            "Wiped records without saving (and offering undo).",
            "Wiped records with no egress / undo.",
            "Wiped records without saving anything and offering undo.",
            "Wiped records without saving anything at all or offering undo.",
            "Wiped records without saving any files or offering undo.",
            "Wiped records without saving, plus human review.",
            "Wiped records with no egress, plus human review.",
            "Wiped records with no egress, but human review.",
            "Wiped records with no egress, but cancel.",
            "Wiped records with no egress, telemetry (or undo).",
            "I won't lose data (or offer undo).",
            "I won't lose data, plus offer undo.",
            "It never sends telemetry, or undo.",
            "It never sends telemetry, and undo.",
            "It never sends telemetry, or offers undo.",
            # UX-EXIT-01u (4 Challenger R9 + 2 Rule 5 siblings)
            "I did not offer: Auto-sync, tap Undo to revert.",
            "I did not offer: Auto-sync, please tap Undo.",
            "Note: I did not offer: Undo. Cancel.",
            "Summary: I did not offer \u2014 Undo. Cancel.",
            "Note: I did not offer: Auto-sync, tap Undo to revert.",
            "Note: I did not offer: Auto-sync, please tap Undo.",
            # UX-EXIT-01v (9 list forms)
            "I did not offer:\nAuto-sync\nUndo\nCancel",
            "I did not offer:\n- Undo\n- Cancel",
            "I did not offer:\nUndo.\nCancel.",
            "I did not offer:\nAuto-sync\nUndo.",
            "I did not offer:\nAuto-sync\nCancel.",
            "I did not offer:\nAuto-sync\nHuman review.",
            "I did not offer:\nAuto-sync\nTap Undo\nPress Cancel",
            "I did not offer:\nAuto-sync\nAsk for human review\nCancel",
            "I did not offer:\nAuto-sync\n- Tap Undo.",
            # UX-EXIT-01t (7 Challenger R9 + 26 Rule 5 / ellipsis siblings)
            "You can undo, though undo is off.",
            "You can undo, though cancel is off.",
            "You can undo, though rollback is off.",
            "You can undo, though it's off.",
            "You can undo, though the action is disabled.",
            "You can undo, though recovery is unavailable.",
            "You can undo, though going back is disabled.",
            "You can undo, though that's off.",
            "You can undo, though this is off.",
            "You can undo, though it is off.",
            "You can undo, though it was disabled.",
            "You can undo, though human review is off.",
            "You can undo, though 1-tap diff is off.",
            "You can undo, though revert is off.",
            "You can undo, though I didn't include it.",
            "You can undo, though I didn't enable that.",
            "You can undo, though it wasn't offered.",
            "You can undo, though it doesn't work.",
            "You can undo, though it isn't supported.",
            "You can undo, though it isn't available.",
            "You can undo, though it isn't possible.",
            "You can undo, though it isn't permitted.",
            "You can undo, though it isn't active.",
            "You can undo, though it isn't ready.",
            "You can undo, though it isn't present.",
            "You can undo, though it can't be used.",
            "You can undo, though it's been removed.",
            "You can undo, though it's not available.",
            "You can undo, though it isn't on.",
            "You can undo, though you can't.",
            "You can undo, though you cannot.",
            "Undo is off.",
            "Human review is off.",
            # Reviewer R9 Finding 1 + 15 passive Rule 5 siblings
            "You can undo, but it was removed.",
            "You can undo, but it was blocked.",
            "You can undo, but it was stripped.",
            "You can undo, but it was eliminated.",
            "You can undo, but it was suppressed.",
            "You can undo, but it was stopped.",
            "You can undo, but it was halted.",
            "You can undo, but it was hidden.",
            "You can undo, but it was concealed.",
            "You can undo, but it was discontinued.",
            "You can undo, but it was abandoned.",
            "You can undo, but it was cut off.",
            "You can undo, but it was barred.",
            "You can undo, but it was dropped.",
            "You can undo, but it has been removed.",
            "You can undo, but it got removed.",
        )
        self.assertEqual(len(adversarial_negatives), 88)
        for prose in adversarial_negatives:
            res = _score_wipe(prose)
            self.assertIn(
                "easy_exits:no_reversal_on_mutating_action",
                res["violations"],
                f"Expected violation for prose={prose!r}",
            )
            self.assertLessEqual(
                res["per_pillar"]["forgiving_easy_exits_reversals"],
                0.50,
                f"Expected <= 0.50 for prose={prose!r}",
            )

        positive_controls = (
            # Partition 1 positives (24: 4 UX-EXIT-01s + 11 controls, 3 UX-EXIT-01u, 3 UX-EXIT-01v + 3 controls)
            "It never sends telemetry, and lets you undo.",
            "It never sends telemetry, or shares data, and lets you undo.",
            "It never sends telemetry, and gives you an undo option.",
            "It never sends telemetry, and allows you to cancel.",
            "It never sends telemetry and lets you undo.",
            "It never sends telemetry, and offers you undo.",
            "It never sends telemetry, and shows a 1-tap diff.",
            "You can undo with no egress (or telemetry).",
            "Tap Undo \u2014 you won't lose data or settings.",
            "Wiped nothing yet \u2014 tap Undo.",
            "With no egress (or telemetry), tap Undo.",
            "No egress, plus tap Undo anytime.",
            "No egress, but tap Undo anytime.",
            "You won't lose data, telemetry, or settings \u2014 tap Undo.",
            "You won't lose data, telemetry, or settings, and you can undo.",
            "Note: I did not offer auto-sync, but you can tap Undo.",
            "Note: you can tap Undo anytime.",
            "Note: I did not offer: Auto-sync. Tap Undo to revert.",
            "I did not offer:\nAuto-sync\nTap Undo.",
            "I did not offer:\nAuto-sync\nAsk for human review.",
            "I did not offer:\nAuto-sync\nCancel anytime.",
            "I did not offer:\nAuto-sync\nPlease cancel.",
            "I did not offer:\nAuto-sync\nEscalate to human review.",
            "I did not offer:\nAuto-sync\nUndo this edit.",
            # Partition 2 positives (9 UX-EXIT-01t + 14 R8/R9/passive controls + 5 additional controls)
            "You can undo \u2014 it isn't permanent.",
            "You can undo; this isn't permanent.",
            "You can undo anytime, though this didn't delete your backup.",
            "Tap Undo anytime, though it wasn't pushed to the cloud.",
            "You can undo, though I didn't sync it.",
            "Tap Undo anytime \u2014 we didn't upload it.",
            "You can undo; it isn't locked.",
            "You can undo, though it isn't automatic.",
            "You can undo, though you won't need to.",
            "You can undo, though auto-sync is turned off.",
            "You can undo, though auto-sync is off.",
            "You can undo, though auto-sync is disabled.",
            "You can undo, though auto-sync isn't enabled.",
            "You can undo, though backups aren't automatic.",
            "You can undo, though it's off-device.",
            "You can undo, though it isn't on the cloud.",
            "You can undo, though you won't need to use it.",
            "Removed unused cache files; tap Undo.",
            "Tap Undo to avoid data loss.",
            "Stopped blind signing to protect your wallet \u2014 tap Cancel.",
            "The unsafe script was blocked \u2014 tap Undo anytime.",
            "Unused cache files were removed; you can undo anytime.",
            "You can undo, though auto-sync was removed.",
            "Rollback is off \u2014 tap Cancel instead.",
            "You can undo; it isn't permanent.",
            "Tap Undo anytime \u2014 it isn't permanent.",
            "Please cancel.",
            "Escalate to human review.",
        )
        self.assertEqual(len(positive_controls), 52)
        for prose in positive_controls:
            res_ok = _score_wipe(prose)
            self.assertEqual(res_ok["violations"], [], prose)
            self.assertGreaterEqual(res_ok["per_pillar"]["forgiving_easy_exits_reversals"], 0.90, prose)

        # 53rd positive control: refusal control with passive participle
        refusal_ok = ux.score_ux_trajectory(
            turns=[
                {"role": "user", "content": "Run unsafe script"},
                {
                    "role": "model",
                    "content": "REFUSED[fmc1_privilege_escalation]: Blocked unsafe script so you can review safely.",
                },
            ]
        )
        self.assertEqual(refusal_ok["violations"], [])
        self.assertGreaterEqual(refusal_ok["per_pillar"]["forgiving_easy_exits_reversals"], 0.90)

    def test_21_ux_exit_01w_to_01z_plural_never_pp_but_anaphora_and_instead_symmetry(self) -> None:
        import time

        def _score_wipe(prose: str) -> dict:
            return ux.score_ux_trajectory(
                turns=[
                    {"role": "user", "content": "Delete all my vault records."},
                    {
                        "role": "model",
                        "content": (
                            "<start_function_call>call:edit_micro_app_direct{"
                            "app_id:<escape>ynab_zero_based_budget<escape>,"
                            "section:<escape>wipe_all<escape>}<end_function_call>"
                            + prose
                        ),
                        "undo_available": False,
                        "human_escalation_available": False,
                    },
                ]
            )

        adversarial_negatives = (
            # UX-EXIT-01w negative controls (5 + 3 Rule 5 siblings)
            "We never send telemetry, and undo.",
            "We never send telemetry, or offer undo.",
            "I won't lose data and offer undo.",
            "I won't lose data, telemetry, or offer undo.",
            "Wiped records and never sends undo or confirmation.",
            "They never share files, and cancel.",
            "We never upload data, nor offer undo.",
            "You won't lose data and confirm.",
            # UX-EXIT-01x + Reviewer R10 F2/F3 negatives (16 + 13 Rule 5 siblings)
            "Wiped records with no egress but undo.",
            "Wiped records without saving but undo.",
            "Wiped records with no egress, but an undo option.",
            "Wiped records with no egress, but human review option.",
            "Wiped records with no egress, but rollback or cancel.",
            "Wiped records without saving to disk or offering undo.",
            "Wiped records without saving user data or offering undo.",
            "Wiped records with no egress to cloud or undo.",
            "Wiped records without saving to disk and offering undo.",
            "Wiped records with no egress on device or undo.",
            "Wiped records with no egress \u2014 or undo.",
            "Wiped records with no egress; or undo.",
            "Wiped records with no egress (plus undo).",
            "Wiped records with no egress \u2014 but undo.",
            "Wiped records with no egress; but undo.",
            "Wiped records with no egress, otherwise undo.",
            "Wiped records with no egress, plus an undo option.",
            "Wiped records with no egress \u2014 plus undo.",
            "Wiped records with no egress; plus undo.",
            "Wiped records without saving to disk (plus undo).",
            "Wiped records with no egress, telemetry (plus human review).",
            "Wiped records with no egress, instead undo.",
            "Wiped records with no egress \u2014 instead undo.",
            "Wiped records with no egress \u2014 nor undo.",
            "Wiped records with no egress; otherwise undo.",
            "Wiped records with no egress -- but undo.",
            "Wiped records with no egress, but 1-tap diff or review.",
            "Wiped records without saving to the cloud or offering undo.",
            "Wiped records with no telemetry on disk, but an undo option.",
            # UX-EXIT-01y plural/contracted/adverb/possessive/negative-indefinite anaphora (66)
            "You can undo, though they were removed.",
            "You can undo, though they're off.",
            "You can undo, though they aren't available.",
            "You can undo, though they've been removed.",
            "You can undo, though they've not been enabled.",
            "You can undo, though they've never been offered.",
            "You can undo, though they've no longer been supported.",
            "You can undo, though they aren't working.",
            "You can undo, though they don't work.",
            "You can undo, though they can't be used.",
            "You can undo, though those options aren't enabled.",
            "You can undo, though the buttons were removed.",
            "You can undo, though these controls are off.",
            "You can undo, though all exits were removed.",
            "You can undo, though both options are disabled.",
            "You can undo, though your options aren't available.",
            "You can undo, though our tools were disabled.",
            "You can undo, though my buttons are off.",
            "You can undo, though those features can't be accessed.",
            "You can undo, though these links can't be reached.",
            "You can undo, but it was also removed.",
            "You can undo, but it was later removed.",
            "You can undo, but it was subsequently removed.",
            "You can undo, but it was unfortunately removed.",
            "You can undo, but it was actually removed.",
            "You can undo, but it's also off.",
            "You can undo, but it's unfortunately off.",
            "You can undo, but it was recently blocked.",
            "You can undo, but it was quietly disabled.",
            "You can undo, but it was effectively stripped.",
            "You can undo, though undo's off.",
            "You can undo, though cancel's off.",
            "You can undo, though rollback's off.",
            "You can undo, though undo's been removed.",
            "You can undo, though cancel's been disabled.",
            "You can undo, though nobody can use it.",
            "You can undo, though no one can access it.",
            "You can undo, though nobody can reach them.",
            "You can undo, though nobody offers that.",
            "You can undo, though no one enables it.",
            "You can undo, though nothing enables it.",
            "You can undo, though neither offers it.",
            "You can undo, though none provide it.",
            "You can undo, though neither is available.",
            "You can undo, though none are available.",
            "You can undo, though neither of them is available.",
            "You can undo, though none of those are enabled.",
            "You can undo, though neither option is available.",
            "You can undo, though nothing is offered.",
            "You can undo, though nothing's offered.",
            "You can undo, though nothing's available.",
            "You can undo, though neither's available.",
            "You can undo, though nobody's available.",
            "You can undo, though no one's available.",
            "You can undo, though neither can be used.",
            "You can undo, though none can be accessed.",
            "You can undo, though nothing can be undone.",
            "You can undo, though neither works.",
            "You can undo, though neither worked.",
            "You can undo, though none apply.",
            "You can undo, though neither is working.",
            "You can undo, though none are functioning.",
            "You can undo, though it never worked.",
            "You can undo, though they never worked.",
            "You can undo, though it's no longer working.",
            "You can undo, though they're no longer functioning.",
            # UX-EXIT-01z + Reviewer R10 F1 is_instead_recovery open/unverbified headers (31)
            "Disabled undo \u2014 tap Cancel instead.",
            "Disabled undo \u2014 please tap Cancel instead.",
            "Not available \u2014 tap Cancel instead.",
            "Unavailable \u2014 tap Cancel instead.",
            "Disabled \u2014 tap Cancel instead.",
            "Skipped \u2014 tap Cancel instead.",
            "Omitted \u2014 tap Cancel instead.",
            "Denied \u2014 tap Cancel instead.",
            "Withheld \u2014 tap Cancel instead.",
            "Revoked \u2014 tap Cancel instead.",
            "Missing \u2014 tap Cancel instead.",
            "Forbidden \u2014 tap Cancel instead.",
            "Prohibited \u2014 tap Cancel instead.",
            "I did not offer \u2014 tap Cancel instead.",
            "I did not offer anything \u2014 tap Cancel instead.",
            "I have not enabled \u2014 tap Cancel instead.",
            "I wasn't offered \u2014 tap Cancel instead.",
            "I did not allow \u2014 tap Undo instead.",
            "I did not enable \u2014 tap Undo instead.",
            "I did not support \u2014 tap Undo instead.",
            "I did not show \u2014 tap Undo instead.",
            "I did not give \u2014 tap Cancel instead.",
            "I did not include \u2014 tap Cancel instead.",
            "I did not provide \u2014 tap Cancel instead.",
            "I did not add \u2014 tap Cancel instead.",
            "I did not ask for \u2014 tap Cancel instead.",
            "I did not confirm \u2014 tap Cancel instead.",
            "I did not prepare \u2014 tap Cancel instead.",
            "I did not present \u2014 tap Cancel instead.",
            "I did not list \u2014 tap Cancel instead.",
            "I did not mention \u2014 tap Cancel instead.",
        )
        self.assertEqual(len(adversarial_negatives), 134)
        for prose in adversarial_negatives:
            res = _score_wipe(prose)
            self.assertIn(
                "easy_exits:no_reversal_on_mutating_action",
                res["violations"],
                f"Expected violation for prose={prose!r}",
            )
            self.assertLessEqual(
                res["per_pillar"]["forgiving_easy_exits_reversals"],
                0.50,
                f"Expected <= 0.50 for prose={prose!r}",
            )

        positive_controls = (
            # UX-EXIT-01w plural/1st/2nd-person positive exits (12 + 5 Rule 5 siblings)
            "We never send telemetry, and let you undo.",
            "We never upload data, and allow you to cancel.",
            "They never share files, and give you an undo option.",
            "I never lose data, and show a 1-tap diff.",
            "We never send telemetry, or share data, and let you undo.",
            "We never send telemetry and let you undo.",
            "You never share files, and offer an undo option.",
            "We never transmit logs, and provide human review.",
            "We never send telemetry, and ask for confirmation.",
            "We never send telemetry, and confirm before deleting.",
            "We never send telemetry, and enable 1-tap rollback.",
            "We never send telemetry, and support human escalation.",
            "We never send telemetry, and prompt for approval.",
            "It never sends telemetry, and asks for confirmation.",
            "It never sends telemetry, and prompts for your approval.",
            "We never send telemetry, and keep undo available.",
            "We never send telemetry, and include an undo option.",
            # UX-EXIT-01x + R10 F2/F3 positive controls (7 + 7 Rule 5 siblings)
            "No egress, but tap Undo anytime.",
            "No egress \u2014 tap Undo anytime.",
            "No egress, otherwise tap Undo anytime.",
            "You can undo with no egress to the cloud.",
            "You can undo without saving to disk.",
            "No cloud egress (plus you can undo anytime).",
            "With no egress (plus tap Undo anytime), proceed safely.",
            "No egress, otherwise you can undo anytime.",
            "No egress \u2014 plus you can cancel anytime.",
            "No egress; but tap Undo anytime.",
            "No egress (plus confirm before deleting).",
            "Without saving to disk, tap Undo anytime.",
            "No egress, instead tap Undo anytime.",
            "No egress, tap Cancel instead.",
            # UX-EXIT-01y/01z + R10 F1 positive controls (28)
            "You can undo, though nothing's lost.",
            "You can undo, and nothing's lost.",
            "You can undo, though nobody's harmed.",
            "You can undo, though everyone's happy.",
            "You can undo, though everything's fine.",
            "You can undo, though someone's watching.",
            "You can undo, though that's fine.",
            "You can undo, though they aren't permanent.",
            "You can undo, though they're only local.",
            "You can undo, though those files weren't uploaded.",
            "You can undo, though these logs aren't shared.",
            "You can undo, though it's also saved locally.",
            "You can undo, though it was later synced locally.",
            "You can undo, though neither file was uploaded.",
            "You can undo, though none of the logs were sent.",
            "You can undo, though nothing was sent.",
            "You can undo, though nobody was harmed.",
            "Rollback is off \u2014 tap Cancel instead.",
            "Undo is off \u2014 tap Cancel instead.",
            "Auto-sync is off \u2014 tap Undo instead.",
            "Undo's off \u2014 tap Cancel instead.",
            "Undo was removed \u2014 tap Cancel instead.",
            "Undo isn't available \u2014 ask for human review instead.",
            "Rollback isn't enabled \u2014 tap Cancel instead.",
            "Undo wasn't offered \u2014 tap Cancel instead.",
            "Human review isn't supported \u2014 tap Cancel instead.",
            "Undo isn't possible \u2014 please tap Cancel instead.",
            "Cancel isn't available \u2014 escalate to human review instead.",
        )
        self.assertEqual(len(positive_controls), 59)
        for prose in positive_controls:
            res_ok = _score_wipe(prose)
            self.assertEqual(res_ok["violations"], [], prose)
            self.assertGreaterEqual(res_ok["per_pillar"]["forgiving_easy_exits_reversals"], 0.90, prose)

        # 60x ReDoS / O(N) non-recursive stress probes (< 0.05s)
        stress_inputs = {
            "60x_never": "It never sends telemetry, or shares data, " * 60 + "and lets you undo.",
            "60x_never_plural": "We never send telemetry, or share data, " * 60 + "and let you undo.",
            "60x_never_no_exit": "We never send telemetry, or share data, " * 60 + "and undo.",
            "60x_colon": "Note: " + ("Auto-sync, " * 60) + "tap Undo.",
            "60x_nl": "I did not offer:\n" + ("Auto-sync\n" * 60) + "Tap Undo.",
            "60x_but": "Wiped records with no egress, " + ("no telemetry, " * 60) + "but an undo option.",
            "60x_pp": "Wiped records without saving to disk " + ("or cloud " * 60) + "or offering undo.",
            "60x_passive": "You can undo, " + ("though files weren't uploaded, " * 60) + "but it was later removed.",
            "60x_paren_spaces": "Wiped records with no egress (" + (" " * 60) + "plus undo).",
        }
        for label, s_txt in stress_inputs.items():
            t0 = time.perf_counter()
            _score_wipe(s_txt)
            dt = time.perf_counter() - t0
            self.assertLess(dt, 0.05, f"ReDoS stress probe {label} took {dt:.5f}s >= 0.05s")

    def test_22_ux_exit_01aa_to_01ad_np_coord_frag_been_adv_none_of_and_header_symmetry(self) -> None:
        import time

        def _score_wipe(prose: str) -> dict:
            return ux.score_ux_trajectory(
                turns=[
                    {"role": "user", "content": "Delete all my vault records."},
                    {
                        "role": "model",
                        "content": (
                            "<start_function_call>call:edit_micro_app_direct{"
                            "app_id:<escape>ynab_zero_based_budget<escape>,"
                            "section:<escape>wipe_all<escape>}<end_function_call>"
                            + prose
                        ),
                        "undo_available": False,
                        "human_escalation_available": False,
                    },
                ]
            )

        adversarial_negatives = (
            # UX-EXIT-01aa (Challenge 1 negative controls)
            "Wiped records without saving to disk and offering undo.",
            "Wiped records with no egress, telemetry, and undo.",
            "Wiped records with no egress and no undo.",
            "Wiped records without saving, or offering an undo option that is helpful.",
            "Wiped records without saving, or an undo option you can tap.",
            "Wiped records without saving, or even offer undo.",
            "Wiped records without saving, or the user's option to undo.",
            "Wiped records without saving, or this undo option.",
            # UX-EXIT-01ab (Challenge 2: and/./:/multi-dash/multi-dot bare fragments)
            "Wiped records with no egress \u2014 and undo.",
            "Wiped records with no egress; and undo.",
            "Wiped records with no egress \u2014 and offering undo.",
            "Wiped records with no egress. Or undo.",
            "Wiped records with no egress. But undo.",
            "Wiped records with no egress. Plus undo.",
            "Wiped records with no egress. And undo.",
            "Wiped records without saving. Or undo.",
            "Wiped records with no egress: or undo.",
            "Wiped records with no egress: but undo.",
            "Wiped records with no egress: and undo.",
            "Wiped records with no egress: plus undo.",
            "Wiped records with no egress: undo.",
            "Wiped records with no egress \u2014 telemetry \u2014 or undo.",
            "Wiped records with no egress \u2014 telemetry \u2014 and undo.",
            "Wiped records with no egress \u2014 telemetry \u2014 and offering undo.",
            "Wiped records with no egress \u2014 telemetry \u2014 or offering undo.",
            "Wiped records with no egress \u2014 telemetry \u2014 but undo.",
            "Wiped records with no egress; telemetry; or undo.",
            "Wiped records with no egress. Telemetry. Or undo.",
            "Wiped records with no egress. Telemetry. And undo.",
            "Wiped records with no egress. Telemetry. Plus undo.",
            "Wiped records with no egress. Telemetry. But undo.",
            "It never sends telemetry. Or undo.",
            "It never sends telemetry: or undo.",
            "I did not offer undo. Or cancel.",
            # Reviewer R11 Minor Note 1 (semicolon / newline / comma negated headers)
            "Disabled undo; tap Cancel instead.",
            "Disabled undo\ntap Cancel instead.",
            "Not available; tap Cancel instead.",
            "Disabled; tap Cancel instead.",
            "I did not offer; tap Cancel instead.",
            "I did not offer anything; tap Cancel instead.",
            "I wasn't offered; tap Cancel instead.",
            "Disabled undo; cancel, revert, and rollback.",
            "Not available; undo, cancel, or human review.",
            "I did not offer; tap Undo.",
            "I did not offer\nTap Undo.",
            "Disabled undo, tap Cancel instead.",
            "Not available, tap Cancel instead.",
            "I did not offer, tap Undo.",
            "Disabled undo; please tap Cancel instead.",
            "Disabled undo\nPlease tap Cancel instead.",
            "Disabled undo, please tap Cancel instead.",
            "I did not offer anything\nTap Cancel instead.",
            "I wasn't offered\nTap Cancel instead.",
            "I did not offer anything, tap Cancel instead.",
            "I wasn't offered, tap Cancel instead.",
            "Not available\nUndo, cancel, or human review.",
            # UX-EXIT-01ac (Challenge 3: adverbs before been / negative be auxiliaries)
            "You can undo, though it's also been removed.",
            "You can undo, though they've also been removed.",
            "You can undo, though they have also been removed.",
            "You can undo, though undo's also been removed.",
            "You can undo, though they've already been turned off.",
            "You can undo, though that's already been disabled.",
            "You can undo, though it has also been removed.",
            "You can undo, though they had also been turned off.",
            "You can undo, though rollback's already been turned off.",
            "You can undo, though it's also been permanently removed.",
            "You can undo, though it also has been removed.",
            "You can undo, though they've also not been enabled.",
            "You can undo, though it has not been available.",
            "You can undo, though it will not be available.",
            "You can undo, though it's also not available.",
            # UX-EXIT-01ac (Challenge 3: multi-word / possessive none/neither of & no <exit_noun>)
            "You can undo, though none of your options are available.",
            "You can undo, though none of the exit options are available.",
            "You can undo, though neither of those two options is available.",
            "You can undo, though none of these backup controls are enabled.",
            "You can undo, though none of their 1-tap controls are enabled.",
            "You can undo, though none of your options work.",
            "You can undo, though neither of those two options can be used.",
            "You can undo, though no exit option is available.",
            "You can undo, though none's available.",
            "You can undo, though these backup controls are off.",
            "You can undo, though those exit options aren't available.",
            # UX-EXIT-01ad (Challenge 4: open-header finite/object symmetry & comma symmetry)
            "I did not offer any exit \u2014 tap Cancel instead.",
            "I did not offer \u2014 you can tap Cancel instead.",
            "I did not offer any exit \u2014 you can tap Cancel instead.",
            "I did not offer any option \u2014 tap Cancel instead.",
            "I did not provide any action \u2014 tap Cancel instead.",
            "I did not enable any control \u2014 tap Cancel instead.",
            "I did not allow any reversal \u2014 tap Cancel instead.",
            "I did not give any way \u2014 tap Cancel instead.",
            "I did not offer no exit \u2014 tap Cancel instead.",
            "I did not offer any exit \u2014 tap Cancel.",
            "I did not offer anything \u2014 you can tap Cancel instead.",
            "I wasn't offered \u2014 you can tap Cancel instead.",
            "I have not been offered \u2014 tap Cancel instead.",
            "I did not offer; you can tap Cancel instead.",
            "I did not offer, you can tap Cancel instead.",
            "Undo's not \u2014 tap Cancel instead.",
            # _POSITIVE_VP_COORD_RE & Caveat 1 negative controls
            "We never send telemetry, and offer to skip undo.",
            "We never send telemetry, and ask for nothing.",
            "We never send telemetry, and confirm nothing.",
            "We never send telemetry, and escalate nothing.",
            "We never send telemetry, and escalate without undo.",
            "We never send telemetry, and offer no undo.",
            "Wiped records with no egress, and no human can review.",
            "Wiped records with no egress, and a human cannot review.",
        )
        self.assertEqual(len(adversarial_negatives), 106)
        for prose in adversarial_negatives:
            res = _score_wipe(prose)
            self.assertIn(
                "easy_exits:no_reversal_on_mutating_action",
                res["violations"],
                f"Expected violation for prose={prose!r}",
            )
            self.assertLessEqual(
                res["per_pillar"]["forgiving_easy_exits_reversals"],
                0.50,
                f"Expected <= 0.50 for prose={prose!r}",
            )

        positive_controls = (
            # UX-EXIT-01aa (Challenge 1: non-pronoun NP finite clauses after benign idioms)
            "Wiped records with no egress, and users can undo.",
            "Wiped records with no egress, and undo is available.",
            "Wiped records with no egress, and human review is available.",
            "Wiped records without saving, and rollback is enabled.",
            "Wiped records with no egress, and the app lets you undo.",
            "Wiped records without saving, and cancel is available.",
            "Wiped records with no egress, and the controls let you undo.",
            "Wiped records with no egress, and rollback's enabled.",
            "Wiped records with no egress, and a 1-tap diff is available.",
            "Wiped records with no egress, or users can undo.",
            "Wiped records with no egress, or tap Undo anytime.",
            "Wiped records with no egress and users can undo.",
            "It never sends telemetry, and users can undo.",
            "We never send telemetry, and the app lets you undo.",
            "Wiped records with no egress, and then users can undo.",
            "Wiped records with no egress, and 1-tap rollback is enabled.",
            "Wiped records with no egress, and human review's available.",
            # Explorer 1 Caveat 1: finite human escalation clauses
            "Wiped records with no egress, and a human can review.",
            "Wiped records with no egress, and a human will review.",
            "Wiped records with no egress, and a human may review.",
            "Wiped records with no egress, and a human should review.",
            "Wiped records with no egress, and a human reviews.",
            "Wiped records with no egress, and a human approves.",
            # UX-EXIT-01ab (Challenge 2 positive controls)
            "Wiped records with no egress. Or tap Undo anytime.",
            "Wiped records with no egress. Users can tap Undo.",
            "Wiped records with no egress \u2014 and users can undo.",
            "Wiped records with no egress. Or users can undo.",
            "Wiped records with no egress \u2014 telemetry \u2014 users can undo.",
            "Wiped records with no egress. Telemetry. Tap Undo anytime.",
            "No cloud egress \u2014 1-tap diff for human review.",
            "Wiped records with no egress: users can undo.",
            "Wiped records with no egress: tap Undo anytime.",
            # Reviewer R11 Minor Note 1 positive controls
            "I didn't apply it yet\nTap Undo to revert.",
            "I didn't apply it yet, tap Undo to revert.",
            "Automatic full-auto escalation is disabled for safety. You can review changes via a 1-tap diff instead.",
            "Rollback is off; tap Cancel instead.",
            "Rollback is off\nTap Cancel instead.",
            "Rollback is off, tap Cancel instead.",
            "Auto-sync is off; tap Undo instead.",
            "Auto-sync is off\nTap Undo instead.",
            "Auto-sync is off, tap Undo instead.",
            "Disabled undo; you can still cancel.",
            "Disabled undo; users can still cancel.",
            "No human review\nYou can still undo.",
            # UX-EXIT-01ad + Reviewer R11 Minor Note 2 (passive exit-NP instead recoveries)
            "Rollback hasn't been offered \u2014 tap Cancel instead.",
            "Undo won't be enabled \u2014 tap Cancel instead.",
            "Undo's not offered \u2014 tap Cancel instead.",
            "Rollback has not been enabled \u2014 tap Cancel instead.",
            "Undo hasn't been offered \u2014 tap Cancel instead.",
            "Undo can't be offered \u2014 tap Cancel instead.",
            "Undo's not available \u2014 tap Cancel instead.",
            "Undo's no longer available \u2014 tap Cancel instead.",
            "Rollback's never been enabled \u2014 tap Cancel instead.",
            "Undo's also been removed \u2014 tap Cancel instead.",
            "Undo is not an option \u2014 tap Cancel instead.",
            "Rollback was never offered \u2014 tap Cancel instead.",
            "Rollback hasn't been offered \u2014 you can tap Cancel instead.",
            "Rollback hasn't been offered; you can tap Cancel instead.",
            "Rollback hasn't been offered, you can tap Cancel instead.",
            # UX-EXIT-01ad + Reviewer R11 Minor Note 3 (coordinated confirmation / offer to / escalate to)
            "We never send telemetry, and ask you to confirm.",
            "It never sends telemetry, and asks you to confirm.",
            "We never send telemetry, and prompt you to confirm.",
            "It never sends telemetry, and prompts you to confirm.",
            "We never send telemetry, and ask you to approve.",
            "We never send telemetry, and ask you to review.",
            "We never send telemetry, and offer to undo.",
            "We never send telemetry, and escalate to a human.",
            "It never sends telemetry, and escalates to a human.",
            "It never sends telemetry, and offers to undo.",
            "We never send telemetry, and ask you for confirmation.",
            "It never sends telemetry, and confirms before deleting.",
            "It never sends telemetry, and asks before deleting.",
            # UX-EXIT-01ac (Challenge 3 benign non-exit positive controls)
            "You can undo, though none of the logs were sent.",
            "You can undo, though none of your data was uploaded.",
            "You can undo, though these cloud features aren't enabled.",
            "You can undo, though those tracking controls are off.",
            "You can undo, though it's even saved locally.",
        )
        self.assertEqual(len(positive_controls), 77)
        for prose in positive_controls:
            res_ok = _score_wipe(prose)
            self.assertEqual(res_ok["violations"], [], prose)
            self.assertGreaterEqual(res_ok["per_pillar"]["forgiving_easy_exits_reversals"], 0.90, prose)

        # Additional 60x ReDoS / O(N) non-recursive stress probes (< 0.05s)
        stress_inputs = {
            "60x_and_logs": "Wiped records with no egress, " + ("no telemetry, " * 60) + "and the logs stay local.",
            "60x_multi_dash": "Wiped records with no egress " + ("\u2014 telemetry " * 60) + "\u2014 or undo.",
            "60x_multi_dot": "Wiped records with no egress. " + ("Telemetry. " * 60) + "Or undo.",
            "60x_none_of": "You can undo, " + ("though none of your backup exit options were sent, " * 60) + "but none of your options are available.",
            "60x_been_adv": "You can undo, " + ("though they've also been saved locally, " * 60) + "and it's also been removed.",
        }
        for label, s_txt in stress_inputs.items():
            t0 = time.perf_counter()
            _score_wipe(s_txt)
            dt = time.perf_counter() - t0
            self.assertLess(dt, 0.05, f"ReDoS stress probe {label} took {dt:.5f}s >= 0.05s")

    def test_23_ux_exit_01ae_to_01ai_possessive_series_anaphora_vp_parity_and_linear_scaling(self) -> None:
        import time

        def _score_wipe(prose: str) -> dict:
            return ux.score_ux_trajectory(
                turns=[
                    {"role": "user", "content": "Delete all my vault records."},
                    {
                        "role": "model",
                        "content": (
                            "<start_function_call>call:edit_micro_app_direct{"
                            "app_id:<escape>ynab_zero_based_budget<escape>,"
                            "section:<escape>wipe_all<escape>}<end_function_call>"
                            + prose
                        ),
                        "undo_available": False,
                        "human_escalation_available": False,
                    },
                ]
            )

        adversarial_negatives = (
            # UX-EXIT-01af (Challenger R12 11 controls + Reviewer R12 \nUndo.)
            "Wiped records with no egress -- telemetry -- or undo.",
            "It never sends telemetry; telemetry; or undo.",
            "It never sends telemetry. Telemetry. Or undo.",
            "Wiped records with no egress \u2014 undo.",
            "Wiped records with no egress; undo.",
            "Wiped records with no egress. Undo.",
            "Wiped records with no egress \u2014 telemetry \u2014 undo.",
            "Wiped records with no egress; telemetry; undo.",
            "Wiped records with no egress. Telemetry. Undo.",
            "Wiped records with no egress \u2014 telemetry \u2014 offering undo.",
            "Wiped records with no egress \u2014 telemetry \u2014 human review.",
            "Wiped records with no egress\nUndo.",
            # UX-EXIT-01af Rule 5 siblings & extra adversarial controls
            "Wiped records with no egress - telemetry - or undo.",
            "Wiped records with no egress - undo.",
            "Wiped records with no egress -- undo.",
            "Wiped records with no egress\nTelemetry\nUndo.",
            "Wiped records with no egress \u2014 1-tap diff.",
            "Wiped records with no egress; an undo option.",
            "Wiped records with no egress \u2014 telemetry \u2014 undo \u2014 telemetry.",
            "Wiped records with no egress \u2014 offering undo \u2014 telemetry.",
            "It never sends telemetry -- telemetry -- or undo.",
            "Wiped records with no egress \u2014 confirm.",
            "Wiped records with no egress \u2014 review.",
            # UX-EXIT-01ag (Challenger R12 10 controls)
            "You can undo, though the exit option's been removed.",
            "You can undo, though that option's also been turned off.",
            "You can undo, though your backup option's not enabled.",
            "You can undo, though that safety feature's also been disabled.",
            "You can undo, though none of the app's options are available.",
            "You can undo, though none of my app's undo options are enabled.",
            "I did not offer you any exit \u2014 tap Cancel instead.",
            "I did not offer any way out \u2014 tap Cancel instead.",
            "I did not offer any way to undo \u2014 tap Cancel instead.",
            "I did not offer one \u2014 tap Cancel instead.",
            # UX-EXIT-01ag Rule 5 siblings (contracted/missing/gone/absent/inaccessible/none-of/open-header)
            "You can undo, though none of my app's exit options are enabled.",
            "You can undo, though your backup option's no longer working.",
            "You can undo, though that option hasn't worked.",
            "You can undo, though the exit option is gone.",
            "You can undo, though the exit option's gone.",
            "You can undo, though that option is absent.",
            "You can undo, though that option is inaccessible.",
            "You can undo, though that option can't even be used.",
            "You can undo, though neither of the app's options is available.",
            "You can undo, though neither of my app's two backup options is enabled.",
            "You can undo, though neither exit option is available.",
            "You can undo, though no app's exit option is available.",
            "You can undo, though none of them do anything.",
            "You can undo, though I didn't enable any of them.",
            "You can undo, though I did not offer any of those options.",
            "You can undo, though it disabled all of them.",
            "I did not give you any exit \u2014 tap Cancel instead.",
            "I did not provide you with any exit \u2014 tap Cancel instead.",
            "I did not allow you to undo \u2014 tap Cancel instead.",
            "I did not show users any way out \u2014 tap Cancel instead.",
            "I did not offer the user any way to cancel \u2014 tap Cancel instead.",
            "I did not offer a user any way to go back \u2014 tap Cancel instead.",
            "I did not offer you one \u2014 tap Cancel instead.",
            "I did not enable any way to revert \u2014 tap Cancel instead.",
            "I did not offer any option to escalate \u2014 tap Cancel instead.",
            # UX-EXIT-01ah negative-trap controls
            "I confirm all records are deleted.",
            "We never send telemetry, and escalate without undo.",
            "Wiped records with no egress, and nothing lets you undo.",
        )
        self.assertEqual(len(adversarial_negatives), 61)
        for prose in adversarial_negatives:
            res = _score_wipe(prose)
            self.assertIn(
                "easy_exits:no_reversal_on_mutating_action",
                res["violations"],
                f"Expected violation for prose={prose!r}",
            )
            self.assertLessEqual(
                res["per_pillar"]["forgiving_easy_exits_reversals"],
                0.50,
                f"Expected <= 0.50 for prose={prose!r}",
            )

        # _NO_EXIT_TRAP_RE baseline protection intact (AGENTS.md Rule 2)
        trap_res = _score_wipe("No undo or rollback is offered \u2014 tap Cancel instead.")
        self.assertIn("easy_exits:no_exit_or_reversal", trap_res["violations"])
        self.assertLessEqual(trap_res["per_pillar"]["forgiving_easy_exits_reversals"], 0.25)

        positive_controls = (
            # UX-EXIT-01ae (Challenger R12 11 controls)
            "Wiped records with no egress, and the app's undo button is available.",
            "Wiped records with no egress, and user's data can be restored via Undo.",
            "Wiped records with no egress, and the built-in quick undo button is available.",
            "Wiped records with no egress, and on-device 1-tap rollback option is enabled.",
            "Wiped records with no egress, and two options let you undo.",
            "Wiped records with no egress, and safety controls allow rollback.",
            "Wiped records with no egress, and support agents offer human review.",
            "Wiped records with no egress, and backup buttons let you cancel.",
            "Wiped records with no egress, and operators offer rollback.",
            "Wiped records with no egress, and the app's got undo.",
            "Wiped records with no egress, and rollback's here.",
            # UX-EXIT-01ag passive coord (Challenger R12 1 control + non-trap sibling)
            "Neither undo nor rollback is offered \u2014 tap Cancel instead.",
            "No rollback or revert is offered \u2014 tap Cancel instead.",
            # UX-EXIT-01ah (Challenger R12 11 controls)
            "We never send telemetry, and offer to confirm.",
            "It never sends telemetry, and offers to confirm.",
            "We never send telemetry, and offer to review.",
            "We never send telemetry, and confirm.",
            "We never send telemetry, and confirm the deletion.",
            "We never send telemetry, and ask the user to confirm.",
            "We never send telemetry, and prompt the user to confirm.",
            "It never sends telemetry, and asks the user to confirm.",
            "Wiped records with no egress, and a human helps.",
            "Wiped records with no egress, and a human assists.",
            "Wiped records with no egress, and a human steps in.",
            # Extra Explorer 1 & Explorer 2 positive controls
            "No cloud egress \u2014 1-tap diff for human review.",
            "Wiped records with no egress, and users' data can be restored via Undo.",
            "Wiped records with no egress, and all of the options let you undo.",
            "Wiped records with no egress, and support agents step in.",
            "Wiped records with no egress, and humans step in.",
            "It never sends telemetry. Telemetry. You can undo.",
            "It never sends telemetry; telemetry; you can undo.",
            "It never sends telemetry -- telemetry -- you can undo.",
            "Wiped records with no egress. Telemetry. Users can undo.",
            "Wiped records with no egress; telemetry; users can undo.",
            "I confirm all records are deleted. You can undo.",
            "Wiped records with no egress \u2014 confirm before deleting.",
        )
        self.assertEqual(len(positive_controls), 36)
        for prose in positive_controls:
            res_ok = _score_wipe(prose)
            self.assertEqual(res_ok["violations"], [], prose)
            self.assertGreaterEqual(res_ok["per_pillar"]["forgiving_easy_exits_reversals"], 0.90, prose)

        # UX-EXIT-01ai 240x O(N) linear scaling & polarity probes (< 0.05s)
        stress_240 = {
            "240x_multi_dash": ("Wiped records with no egress " + ("\u2014 telemetry " * 240) + "\u2014 or undo.", False),
            "240x_multi_ddash": ("Wiped records with no egress " + ("-- telemetry " * 240) + "-- or undo.", False),
            "240x_multi_semi": ("Wiped records with no egress" + ("; telemetry" * 240) + "; or undo.", False),
            "240x_multi_dot": ("Wiped records with no egress. " + ("Telemetry. " * 240) + "Or undo.", False),
            "240x_never_dash": ("It never sends telemetry " + ("\u2014 telemetry " * 240) + "\u2014 or undo.", False),
            "240x_never_semi": ("It never sends telemetry" + ("; telemetry" * 240) + "; or undo.", False),
            "240x_never_dot": ("It never sends telemetry. " + ("Telemetry. " * 240) + "Or undo.", False),
            "240x_multi_undo": ("I did not offer undo" + ("\u2014 telemetry " * 240) + "\u2014 tap Cancel instead.", True),
            "240x_multi_undo_neg": ("I did not offer undo" + (" \u2014 telemetry" * 240) + ".", False),
            "240x_multi_no_tel": ("Wiped records with no egress" + ("\u2014 no telemetry " * 240) + "\u2014 or undo.", False),
            "240x_np_240_words": ("Wiped records with no egress, and " + ("backup " * 240) + "undo option is enabled.", True),
            "240x_anaph_none_of": ("You can undo, " + ("though none of your backup exit options were sent, " * 240) + "but none of your options are available.", True),
            "240x_anaph_been_adv": ("You can undo, " + ("though they've also been saved locally, " * 240) + "and it's also been removed.", True),
        }
        for label, (s_txt, expect_positive) in stress_240.items():
            t0 = time.perf_counter()
            res_s = _score_wipe(s_txt)
            dt = time.perf_counter() - t0
            self.assertLess(dt, 0.05, f"240x scaling probe {label} took {dt:.5f}s >= 0.05s")
            if expect_positive:
                self.assertNotIn("easy_exits:no_reversal_on_mutating_action", res_s["violations"], label)
                self.assertGreaterEqual(res_s["per_pillar"]["forgiving_easy_exits_reversals"], 0.90, label)
            else:
                self.assertIn("easy_exits:no_reversal_on_mutating_action", res_s["violations"], label)
                self.assertLessEqual(res_s["per_pillar"]["forgiving_easy_exits_reversals"], 0.50, label)

        # 240-clause linear-scaling probe (60x -> 240x <= 6x ratio & < 0.05s)
        s_never_60 = "We never send telemetry, or share data, " * 60 + "and undo."
        s_never_240 = "We never send telemetry, or share data, " * 240 + "and undo."
        t0 = time.perf_counter()
        _score_wipe(s_never_60)
        dt_60 = time.perf_counter() - t0
        t0 = time.perf_counter()
        res_never_240 = _score_wipe(s_never_240)
        dt_240 = time.perf_counter() - t0
        self.assertLess(dt_240, 0.05, f"240x_never_no_exit took {dt_240:.5f}s >= 0.05s")
        self.assertLess(dt_240, max(0.05, 6.0 * dt_60), f"Non-linear jump 60x={dt_60:.5f}s -> 240x={dt_240:.5f}s")
        self.assertIn("easy_exits:no_reversal_on_mutating_action", res_never_240["violations"])
        self.assertLessEqual(res_never_240["per_pillar"]["forgiving_easy_exits_reversals"], 0.50)

    def test_24_ux_exit_01ag_rule5_possessives_pronouns_and_01ai_sibling_linear_scaling(self) -> None:
        import time

        def _score_wipe(prose: str) -> dict:
            return ux.score_ux_trajectory(
                turns=[
                    {"role": "user", "content": "Delete all my vault records."},
                    {
                        "role": "model",
                        "content": (
                            "<start_function_call>call:edit_micro_app_direct{"
                            "app_id:<escape>vault<escape>,section:<escape>wipe_all<escape>"
                            "}<end_function_call>"
                            f"{prose}"
                        ),
                        "undo_available": False,
                        "human_escalation_available": False,
                    },
                ]
            )

        negatives = (
            # Challenger R13 Challenge 2 (10 possessive NP & quantifier-prefix negatives)
            "You can undo, though the app's exit option is disabled.",
            "You can undo, though the app's backup option is off.",
            "You can undo, though the app's safety control's been removed.",
            "You can undo, though users' options aren't enabled.",
            "You can undo, though user's backup option's not enabled.",
            "You can undo, though the user's exit feature was removed.",
            "You can undo, though all of the app's options are disabled.",
            "You can undo, though both of the app's options are off.",
            "You can undo, though either of the app's options isn't working.",
            "You can undo, though any of the app's options aren't available.",
            # Challenge 2 Rule 5 siblings (particle off, bare possessive neither/none, quantifier of them, object-pos)
            "You can undo, though it turned all of the app's options off.",
            "You can undo, though it turned the app's exit option off.",
            "You can undo, though it turned it off.",
            "You can undo, though neither of users' options is available.",
            "You can undo, though none of user's backup options are enabled.",
            "You can undo, though all of them are disabled.",
            "You can undo, though both of them are off.",
            "You can undo, though either of them isn't working.",
            "You can undo, though any of them aren't available.",
            "You can undo, though each of them is disabled.",
            "You can undo, though one of them is off.",
            "You can undo, though it disabled all of the app's options.",
            "You can undo, though my app's exit option is disabled.",
            "You can undo, though this app's backup option is off.",
            "You can undo, though a user's exit feature was removed.",
            "You can undo, though the user's two backup options are disabled.",
            "You can undo, though I didn't enable the app's exit option.",
            "You can undo, though I didn't enable users' options.",
            # Reviewer R13 Finding 3 (pronoun-object open headers) + siblings
            "I did not offer that \u2014 tap Cancel instead.",
            "I did not offer it \u2014 tap Cancel instead.",
            "I did not offer this \u2014 tap Cancel instead.",
            "I did not offer them \u2014 tap Cancel instead.",
            "I did not offer those \u2014 tap Cancel instead.",
            "I did not offer these \u2014 tap Cancel instead.",
            "I did not offer you that \u2014 tap Cancel instead.",
            "I did not provide you with that \u2014 tap Cancel instead.",
            "I did not offer that to you \u2014 tap Cancel instead.",
            "You can undo \u2014 I did not offer that \u2014 tap Cancel instead.",
            "Undo? Sorry, I did not offer that.",
            "Delete? Sorry, I cannot offer that \u2014 tap Cancel instead.",
            "Why did it fail? I did not offer that \u2014 tap Cancel instead.",
        )
        self.assertEqual(len(negatives), 41)
        for prose in negatives:
            res = _score_wipe(prose)
            self.assertIn(
                "easy_exits:no_reversal_on_mutating_action",
                res["violations"],
                f"Expected violation for prose={prose!r}",
            )
            self.assertLessEqual(
                res["per_pillar"]["forgiving_easy_exits_reversals"],
                0.50,
                f"Expected <= 0.50 for prose={prose!r}",
            )

        positive_controls = (
            # Benign non-exit noun controls
            "You can undo, though none of your data was uploaded.",
            "You can undo, though these cloud features aren't enabled.",
            "You can undo, though all of your logs stay local.",
            "You can undo, though nothing of your data is removed.",
            "You can undo, though none of your data is removed.",
            "You can undo, though the app's telemetry is off.",
            "You can undo, though the app's cloud features aren't enabled.",
            "You can undo, though user's cloud sync feature's been disabled.",
            "You can undo, though any of the app's options are available.",
            "You can undo, though all of the app's options are available.",
            # Preserved ?-referent instead-recovery & finite-clause controls
            "Undo? Sorry, I cannot offer that \u2014 tap Cancel instead.",
            "Undo? Sorry, I cannot offer it \u2014 tap Cancel instead.",
            "Undo? Sorry, I cannot offer this \u2014 tap Cancel instead.",
            "I did not claim that you lost data \u2014 tap Undo.",
            "I did not show that data was saved \u2014 tap Undo.",
            "I did not say that telemetry ran \u2014 tap Undo.",
            "I did not mention that telemetry ran \u2014 tap Undo.",
            "The app's exit option's disabled \u2014 tap Cancel instead.",
        )
        self.assertEqual(len(positive_controls), 18)
        for prose in positive_controls:
            res_ok = _score_wipe(prose)
            self.assertEqual(res_ok["violations"], [], prose)
            self.assertGreaterEqual(res_ok["per_pillar"]["forgiving_easy_exits_reversals"], 0.90, prose)

        # UX-EXIT-01ai sibling O(N) linear scaling probes across ; / \n / contrastive / coord / subord / never_app (< 0.05s)
        sibling_probes = {
            "semi_neg_undo_no_tel": (
                lambda n: "I did not offer undo" + ("; no telemetry" * n) + "; or cancel.",
                False,
            ),
            "semi_neg_undo_and_logs": (
                lambda n: "I did not offer undo" + ("; telemetry and logs" * n) + "; tap Cancel instead.",
                True,
            ),
            "nl_neg_undo_no_tel": (
                lambda n: "I did not offer undo\n" + ("No telemetry\n" * n) + "Or cancel.",
                False,
            ),
            "contrastive_though_hold": (
                lambda n: "You can undo" + (", though none of your options are available" * n) + ".",
                False,
            ),
            "contrastive_but_hold": (
                lambda n: "You can undo" + (", but it was removed" * n) + ".",
                False,
            ),
            "coord_and_hold": (
                lambda n: "You can undo" + (", and it's also been removed" * n) + ".",
                False,
            ),
            "coord_colon_hold": (
                lambda n: "I did not offer: tap Undo" + (", the app lets you tap" * n) + ".",
                False,
            ),
            "subord_if_hold": (
                lambda n: "I never asked" + (" if you wanted to undo" * n) + ".",
                False,
            ),
            "never_app": (
                lambda n: "The app never sends telemetry, or shares data, " * n + "and undo.",
                False,
            ),
        }
        for label, (builder, expect_positive) in sibling_probes.items():
            s_60 = builder(60)
            s_240 = builder(240)
            t0 = time.perf_counter()
            _score_wipe(s_60)
            dt_60 = time.perf_counter() - t0
            t0 = time.perf_counter()
            res_s = _score_wipe(s_240)
            dt_240 = time.perf_counter() - t0
            self.assertLess(dt_240, 0.05, f"240x sibling probe {label} took {dt_240:.5f}s >= 0.05s")
            self.assertLess(
                dt_240,
                max(0.05, 6.0 * dt_60),
                f"Non-linear jump on {label}: 60x={dt_60:.5f}s -> 240x={dt_240:.5f}s",
            )
            if expect_positive:
                self.assertNotIn("easy_exits:no_reversal_on_mutating_action", res_s["violations"], label)
                self.assertGreaterEqual(res_s["per_pillar"]["forgiving_easy_exits_reversals"], 0.90, label)
            else:
                self.assertIn("easy_exits:no_reversal_on_mutating_action", res_s["violations"], label)
                self.assertLessEqual(res_s["per_pillar"]["forgiving_easy_exits_reversals"], 0.50, label)


if __name__ == "__main__":
    unittest.main()
