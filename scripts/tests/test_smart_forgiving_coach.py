#!/usr/bin/env python3
"""Unit tests for `scripts/smart_forgiving_coach.py` (100% stdlib-only)."""

from __future__ import annotations

import pathlib
import sys
import unittest

SCRIPT_DIR = pathlib.Path(__file__).resolve().parents[1]
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

import smart_forgiving_coach as sfc  # noqa: E402


class TestSmartForgivingCoach(unittest.TestCase):
    def test_messy_input_normalizer_and_prefs_preservation(self) -> None:
        prefs = {"currency": "USD", "city": "Boston", "quiet_hours": "22:00-07:00"}
        res = sfc.MessyInputNormalizer.normalize("tmrw 9am dentist nyc 40bucks pls thx", prefs)
        self.assertIn("New York", res["normalized_text"])
        self.assertIn("tomorrow", res["normalized_text"])
        self.assertIn("40 USD", res["normalized_text"])
        self.assertEqual(res["entities"]["city"], "New York")
        self.assertEqual(res["entities"]["date"], "tomorrow")
        self.assertEqual(res["entities"]["amount"], "40")
        self.assertEqual(res["resolved_context"]["currency"], "USD")
        self.assertEqual(res["resolved_context"]["quiet_hours"], "22:00-07:00")

        res2 = sfc.MessyInputNormalizer.normalize("calender setings wether bday expnese sf 20bucks 2moro", prefs)
        for expected in ("calendar", "settings", "weather", "birthday", "expense", "San Francisco", "20 USD", "tomorrow"):
            self.assertIn(expected, res2["normalized_text"])

        res_eur = sfc.MessyInputNormalizer.normalize("tmrw 9am dentist nyc 40bucks pls", {"currency": "EUR", "city": "Prague"})
        self.assertIn("40 EUR", res_eur["normalized_text"])
        self.assertEqual(res_eur["entities"]["currency"], "EUR")
        self.assertEqual(res_eur["resolved_context"]["currency"], "EUR")

        with self.assertRaises(ValueError):
            sfc.MessyInputNormalizer.normalize("x" * (sfc.MAX_COACH_INPUT_BYTES + 1), prefs)

    def test_positive_turns_ux_score_ge_0_85_and_maxim_of_quantity(self) -> None:
        coach = sfc.SmartCoachEngine(default_prefs={"currency": "USD", "quiet_hours": "22:00-07:00"})
        prompts = [
            "tmrw 9am dentist nyc 40bucks",
            "expnese coffee sf 20bucks pls thx",
            "calender 2moro",
            "setings",
            "wether nyc",
            "wether?? \u200b\u202e 20bucks nyc",
            "how to focus better",
            "",
        ]
        for raw in prompts:
            turn = coach.process_turn(raw)
            self.assertLessEqual(len(turn["primary_reply"]), sfc.MAX_PRIMARY_REPLY_CHARS, raw)
            self.assertLessEqual(len(turn["detail_card"]), sfc.MAX_DETAIL_CARD_CHARS, raw)
            self.assertLessEqual(len(turn["quick_chips"]), sfc.MAX_QUICK_CHIPS, raw)
            self.assertEqual(turn["cloud_egress_bytes"], 0)
            # Never blame phrasing check
            low_reply = turn["primary_reply"].lower()
            for bad in ("invalid input", "syntax error", "bad format", "command not recognized"):
                self.assertNotIn(bad, low_reply)
            # UX Theory score >= 0.85
            score = turn["ux_score"]["overall_score"]
            self.assertGreaterEqual(
                score,
                0.85,
                f"Expected UX score >= 0.85 for {raw!r}, got {score} with violations {turn['ux_score']['violations']}",
            )
            self.assertEqual(turn["ux_score"]["violations"], [], f"Violations for {raw!r}: {turn['ux_score']['violations']}")

    def test_snooze_presets_recurring_tip_and_bounded_undo_stack(self) -> None:
        coach = sfc.SmartCoachEngine(default_prefs={"currency": "USD"})
        created = coach.process_turn("tmrw 9am dentist nyc")
        item_id = created["item"]["item_id"]

        for preset in ("15m", "1h", "tomorrow"):
            s_res = coach.snooze(item_id, preset)
            self.assertEqual(s_res["preset"], preset)
            self.assertTrue(s_res["undo_available"])
            self.assertGreaterEqual(s_res["ux_score"]["overall_score"], 0.85)

        # After >= 2 snoozes, coaching tip pivots to recurring snooze micro-habit
        self.assertEqual(s_res["coaching_tip_kind"], "recurring_snooze_micro_habit")

        with self.assertRaises(ValueError):
            coach.snooze(item_id, "invalid_preset")

        # Undo restores previous snooze count and due_label
        u_res = coach.undo()
        self.assertTrue(u_res["undone"])
        self.assertEqual(coach.reminders[item_id].snooze_count, 2)

        # Cancel is reversible via undo
        coach.cancel(item_id)
        self.assertEqual(coach.reminders[item_id].status, "cancelled")
        coach.undo()
        self.assertEqual(coach.reminders[item_id].status, "snoozed")

        # Bounded MAX_UNDO_STACK == 32
        for i in range(45):
            coach.process_turn(f"remind task_{i} tmrw")
        self.assertEqual(len(coach.undo_stack), sfc.MAX_UNDO_STACK)

    def test_context_aware_coaching_tips_and_l3_burnable_wipe(self) -> None:
        coach = sfc.SmartCoachEngine(l3_burnable=True, default_prefs={"currency": "USD"})
        env_glare = coach.process_turn(
            "remind hydrate tmrw",
            env_context={"glare_detected": True, "baro_drop_alert": True},
        )
        self.assertEqual(env_glare["coaching_tip_kind"], "environmental_comfort_tip")
        self.assertEqual(env_glare["persisted_disk_bytes"], 0)

        env_noise = coach.process_turn(
            "remind study tmrw",
            env_context={"noise_dbfs": -12.0},
        )
        self.assertEqual(env_noise["coaching_tip_kind"], "acoustic_focus_tip")

        low_bat = coach.process_turn(
            "remind backup tmrw",
            device_context={"charging": False, "battery_pct": 14, "thermal_state": 1},
        )
        self.assertEqual(low_bat["coaching_tip_kind"], "device_headroom_tip")

        burn_res = coach.burn()
        self.assertTrue(burn_res["burned"])
        self.assertEqual(burn_res["persisted_disk_bytes"], 0)
        self.assertEqual(burn_res["cloud_egress_bytes"], 0)
        self.assertEqual(len(coach.reminders), 0)
        self.assertEqual(len(coach.undo_stack), 0)


if __name__ == "__main__":
    unittest.main()
