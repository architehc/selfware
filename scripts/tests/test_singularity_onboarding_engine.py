#!/usr/bin/env python3
"""Unit tests for scripts/singularity_onboarding_engine.py (100% stdlib unittest)."""

from __future__ import annotations

import io
import json
import pathlib
import sys
import tempfile
import unittest
from contextlib import redirect_stdout

SCRIPTS_DIR = pathlib.Path(__file__).resolve().parents[1]
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import singularity_onboarding_engine as soe  # noqa: E402


def _all_privacy() -> dict[str, bool]:
    return {k: True for k in soe.PRIVACY_MILESTONE_WEIGHTS}


def _all_capability() -> dict[str, bool]:
    return {k: True for k in soe.CAPABILITY_MILESTONE_WEIGHTS}


class TestSingularityOnboardingEngine(unittest.TestCase):
    def test_01_milestone_weights_sum_to_100_on_both_axes(self) -> None:
        self.assertEqual(sum(soe.PRIVACY_MILESTONE_WEIGHTS.values()), 100)
        self.assertEqual(sum(soe.CAPABILITY_MILESTONE_WEIGHTS.values()), 100)
        self.assertEqual(len(soe.PRIVACY_MILESTONE_WEIGHTS), 7)
        self.assertEqual(len(soe.CAPABILITY_MILESTONE_WEIGHTS), 7)

    def test_02_all_seven_ranks_reachable_and_monotonic(self) -> None:
        p_keys = list(soe.PRIVACY_MILESTONE_WEIGHTS.keys())
        c_keys = list(soe.CAPABILITY_MILESTONE_WEIGHTS.keys())
        ladder = [
            (p_keys[:1], c_keys[:1], 1),  # P=20, C=15 -> Lv.1
            (p_keys[:2], c_keys[:1], 2),  # P=35, C=15 -> Lv.2
            (p_keys[:3], c_keys[:1], 3),  # P=50, C=15 -> Lv.3
            (p_keys[:4], c_keys[:3], 4),  # P=65, C=40 -> Lv.4
            (p_keys[:5], c_keys[:4], 5),  # P=80, C=55 -> Lv.5
            (p_keys[:6], c_keys[:6], 6),  # P=90, C=85 -> Lv.6
            (p_keys[:7], c_keys[:7], 7),  # P=100, C=100 -> Lv.7
        ]
        visited_ranks = []
        for p_sub, c_sub, expected_rank in ladder:
            ev = soe.evaluate_singularity_state(
                soe.SingularityStateInput(
                    privacy_flags={k: True for k in p_sub},
                    capability_flags={k: True for k in c_sub},
                )
            )
            self.assertEqual(ev.rank_level, expected_rank)
            visited_ranks.append(ev.rank_level)
        self.assertEqual(visited_ranks, [1, 2, 3, 4, 5, 6, 7])

    def test_03_honest_breach_cap_on_unconsented_egress_bytes(self) -> None:
        ev = soe.evaluate_singularity_state(
            soe.SingularityStateInput(
                privacy_flags=_all_privacy(),
                capability_flags=_all_capability(),
                unconsented_egress_bytes=64,
            )
        )
        self.assertEqual(ev.raw_privacy_score, 100)
        self.assertEqual(ev.privacy_score, 40)
        self.assertEqual(ev.rank_level, 3)
        self.assertTrue(ev.honest_breach_cap_active)
        self.assertEqual(ev.trust_state, "breach_capped")
        self.assertFalse(ev.renders_green_badge)

    def test_04_honest_breach_cap_on_unboxed_quarantined_model(self) -> None:
        ev = soe.evaluate_singularity_state(
            soe.SingularityStateInput(
                privacy_flags=_all_privacy(),
                capability_flags=_all_capability(),
                unboxed_quarantined_model=True,
            )
        )
        self.assertEqual(ev.privacy_score, 40)
        self.assertEqual(ev.rank_level, 3)
        self.assertTrue(ev.honest_breach_cap_active)
        self.assertFalse(ev.renders_green_badge)
        self.assertFalse(ev.mechanistic_compute.glass_box_halting_verified)
        self.assertGreater(ev.mechanistic_compute.latent_convergence_residual, 0.5)

    def test_05_breach_never_inflates_low_privacy_user(self) -> None:
        ev = soe.evaluate_singularity_state(
            soe.SingularityStateInput(
                privacy_flags={"airgap_zero_egress": True},
                capability_flags={"first_voice_app_sculpted": True},
                unconsented_egress_bytes=1,
            )
        )
        self.assertEqual(ev.privacy_score, 20)
        self.assertEqual(ev.rank_level, 1)
        self.assertFalse(ev.renders_green_badge)

    def test_06_zero_streak_decay_over_30_and_365_idle_days(self) -> None:
        base = soe.evaluate_singularity_state(
            soe.SingularityStateInput(
                privacy_flags=_all_privacy(),
                capability_flags=_all_capability(),
                offline_idle_days=0,
            )
        )
        for idle in (7, 30, 90, 365):
            later = soe.evaluate_singularity_state(
                soe.SingularityStateInput(
                    privacy_flags=_all_privacy(),
                    capability_flags=_all_capability(),
                    offline_idle_days=idle,
                )
            )
            self.assertEqual(later.privacy_score, base.privacy_score)
            self.assertEqual(later.capability_score, base.capability_score)
            self.assertEqual(later.rank_level, base.rank_level)
            self.assertEqual(later.streak_decay_penalty, 0)

    def test_07_first_breath_60_second_three_step_budget(self) -> None:
        fb = soe.build_first_breath_onboarding()
        self.assertEqual(len(fb["steps"]), 3)
        self.assertLessEqual(fb["total_duration_seconds"], 60)
        self.assertEqual(fb["total_duration_seconds"], 60)
        self.assertEqual(fb["cloud_egress_bytes"], 0)
        self.assertFalse(fb["account_signup_required"])
        self.assertTrue(fb["one_tap_undo_armed"])
        self.assertEqual(fb["resulting_evaluation"]["rank_level"], 1)
        self.assertEqual(fb["resulting_evaluation"]["privacy_score"], 20)
        self.assertEqual(fb["resulting_evaluation"]["capability_score"], 15)

    def test_08_proven_100_archetypes_catalog_deterministic(self) -> None:
        cat = soe.build_proven_100_archetypes()
        self.assertEqual(len(cat), 100)
        self.assertEqual(len({c["archetype_id"] for c in cat}), 100)
        self.assertTrue(all(c["egress_bytes"] == 0 for c in cat))

    def test_09_messy_natural_voice_forgiveness_scrubs_disfluencies(self) -> None:
        res = soe.forgive_messy_voice_intent(
            "um, uh wait—make me a dark receipt vault, actually zero cloud"
        )
        self.assertTrue(res["disfluencies_forgiven"])
        self.assertEqual(res["local_asr_egress_bytes"], 0)
        self.assertEqual(res["matched_archetype"]["title"], "Receipt Vault")
        self.assertIn("Obsidian", res["inferred_style_cue"])

    def test_10_quest_compass_grice_maxim_1_to_3_cards_across_all_states(self) -> None:
        states = [
            soe.SingularityStateInput(),
            soe.SingularityStateInput(privacy_flags=_all_privacy()),
            soe.SingularityStateInput(
                privacy_flags=_all_privacy(), capability_flags=_all_capability()
            ),
            soe.SingularityStateInput(
                privacy_flags=_all_privacy(),
                capability_flags=_all_capability(),
                unboxed_quarantined_model=True,
            ),
        ]
        for st in states:
            cards = soe.recommend_next_unlocks(st)
            self.assertGreaterEqual(len(cards), 1)
            self.assertLessEqual(len(cards), 3)

    def test_11_quest_compass_all_cards_strictly_le_280_chars_and_zero_jargon(self) -> None:
        for spec in soe._QUEST_CATALOG:
            card = soe._build_card(spec)
            self.assertLessEqual(card.char_count, 280)
            self.assertEqual(card.char_count, len(card.card_text))
            for tok in soe._FORBIDDEN_JARGON_TOKENS:
                self.assertNotIn(tok, card.card_text.lower())

    def test_12_quest_compass_universal_1tap_undo_and_1tap_skip_respected(self) -> None:
        base_state = soe.SingularityStateInput(
            privacy_flags={"airgap_zero_egress": True},
            capability_flags={"first_voice_app_sculpted": True},
            persona_hint="minimalist",
        )
        initial = soe.recommend_next_unlocks(base_state)
        self.assertTrue(all(c.one_tap_undo and c.one_tap_skip for c in initial))
        first_qid = initial[0].quest_id
        after_skip = soe.recommend_next_unlocks(
            soe.SingularityStateInput(
                privacy_flags=base_state.privacy_flags,
                capability_flags=base_state.capability_flags,
                skipped_quests=(first_qid,),
                persona_hint="minimalist",
            )
        )
        self.assertNotIn(first_qid, [c.quest_id for c in after_skip])

    def test_13_quest_compass_prioritizes_breach_containment_first(self) -> None:
        cards = soe.recommend_next_unlocks(
            soe.SingularityStateInput(
                privacy_flags=_all_privacy(),
                capability_flags=_all_capability(),
                unboxed_quarantined_model=True,
                unconsented_egress_bytes=128,
            )
        )
        self.assertEqual(cards[0].quest_id, "quest_contain_unboxed_model")
        self.assertEqual(cards[1].quest_id, "quest_reseal_outbound_airlock")

    def test_14_zero_telemetry_and_cloud_leaderboard_egress_everywhere(self) -> None:
        summary = soe.build_engine_summary()
        self.assertTrue(
            summary["anti_dark_pattern_invariants"]["zero_telemetry_egress_verified"]
        )
        for j in summary["journeys"]:
            self.assertEqual(j["total_telemetry_egress_bytes"], 0)
            self.assertEqual(j["total_streak_decay_penalty"], 0)

    def test_15_rank7_defining_self_singularity_three_pillars_verified(self) -> None:
        ev = soe.evaluate_singularity_state(
            soe.SingularityStateInput(
                privacy_flags=_all_privacy(),
                capability_flags=_all_capability(),
            )
        )
        self.assertEqual(ev.rank_level, 7)
        self.assertEqual(ev.trust_state, "verified_defining_self_singularity")
        mc = ev.mechanistic_compute
        self.assertEqual(mc.verified_privacy_unlocks, 7)
        self.assertEqual(mc.verified_capability_unlocks, 7)
        self.assertGreaterEqual(mc.decode_tok_per_sec, 35.0)
        self.assertLessEqual(mc.ttft_ms, 120.0)
        self.assertEqual(mc.active_silicon_planes, 4)
        self.assertGreaterEqual(mc.looped_depth_per_byte_amplification, 3.0)
        self.assertEqual(mc.loop_steps_l, 4)
        self.assertLessEqual(mc.latent_convergence_residual, 0.08)
        self.assertGreaterEqual(mc.lora_subspace_orthogonality, 0.90)
        self.assertTrue(mc.defining_self_singularity_verified)

    def test_16_rank7_honestly_holds_at_rank6_if_compute_speed_gate_unmet(self) -> None:
        ev = soe.evaluate_singularity_state(
            soe.SingularityStateInput(
                privacy_flags=_all_privacy(),
                capability_flags=_all_capability(),
                override_decode_tok_per_sec=19.5,
            )
        )
        self.assertEqual(ev.rank_level, 6)
        self.assertEqual(ev.trust_state, "compute_or_latent_gate_pending")
        self.assertFalse(ev.renders_green_badge)

    def test_17_rank7_honestly_holds_at_rank6_if_latent_gate_unmet(self) -> None:
        st = soe.SingularityStateInput(
            privacy_flags=_all_privacy(),
            capability_flags=_all_capability(),
            override_loop_residuals=(0.62, 0.48, 0.33, 0.21),
            override_lora_orthogonality=0.72,
        )
        ev = soe.evaluate_singularity_state(st)
        self.assertEqual(ev.rank_level, 6)
        self.assertFalse(ev.mechanistic_compute.mechanistic_latent_gate_verified)
        cards = soe.recommend_next_unlocks(st)
        self.assertEqual(cards[0].quest_id, "quest_tune_compute_and_latent_loops")

    def test_18_five_simulated_journeys_and_fault_drill_recovery(self) -> None:
        journeys = soe.simulate_user_journeys()
        self.assertEqual(len(journeys), 5)
        by_id = {j["journey_id"]: j for j in journeys}
        fault = by_id["honest_fault_drill"]
        ranks = [cp["evaluation"]["rank_level"] for cp in fault["checkpoints"]]
        self.assertEqual(ranks, [1, 4, 6, 3, 6, 7])
        self.assertTrue(all(j["all_checkpoints_invariants_hold"] for j in journeys))

    def test_19_png_renderer_produces_valid_crc_verified_png(self) -> None:
        summary = soe.build_engine_summary()
        with tempfile.TemporaryDirectory() as tmp:
            png_path = pathlib.Path(tmp) / "self_singularity_user_journey_map.png"
            meta = soe.render_journey_map_png(summary, png_path)
            self.assertEqual((meta["width"], meta["height"]), (1680, 1180))
            w, h = soe.inspect_png_header(png_path.read_bytes())
            self.assertEqual((w, h), (1680, 1180))

    def test_20_cli_json_and_out_dir_end_to_end(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            buf = io.StringIO()
            with redirect_stdout(buf):
                rc = soe.main(
                    ["--simulate-journeys", "--render-png", "--out-dir", tmp, "--json"]
                )
            self.assertEqual(rc, 0)
            payload = json.loads(buf.getvalue())
            self.assertEqual(len(payload["journeys"]), 5)
            self.assertTrue((pathlib.Path(tmp) / "report.md").is_file())
            self.assertTrue((pathlib.Path(tmp) / "summary.json").is_file())
            self.assertTrue(
                (pathlib.Path(tmp) / "self_singularity_user_journey_map.png").is_file()
            )


if __name__ == "__main__":
    unittest.main()
