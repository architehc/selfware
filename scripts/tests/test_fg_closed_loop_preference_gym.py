#!/usr/bin/env python3
"""Hermetic Python 3.9+ stdlib-only unittest suite for fg_closed_loop_preference_gym."""
from __future__ import annotations

import io
import json
import re
import sys
import tempfile
import tokenize
import unittest
from contextlib import redirect_stdout
from pathlib import Path

SCRIPTS_DIR = Path(__file__).resolve().parent.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import fg_closed_loop_preference_gym as cl_gym  # noqa: E402
import fg_multimodal_40interactions_gym as base_gym  # noqa: E402


def _find_fstring_backslash_expressions(py_path: Path) -> list[str]:
    """Detect Python <3.12 illegal backslashes inside f-string `{...}` expressions."""
    offenders: list[str] = []
    src = py_path.read_text(encoding="utf-8")
    reader = io.StringIO(src).readline
    for tok in tokenize.generate_tokens(reader):
        if tok.type != tokenize.STRING:
            continue
        raw = tok.string
        prefix_match = re.match(r"^([A-Za-z]+)", raw)
        if not prefix_match or "f" not in prefix_match.group(1).lower():
            continue
        # Inspect balanced `{...}` spans inside f-string literals
        i = 0
        depth = 0
        expr_start = 0
        while i < len(raw):
            ch = raw[i]
            if ch == "{" and i + 1 < len(raw) and raw[i + 1] == "{":
                i += 2
                continue
            if ch == "}" and i + 1 < len(raw) and raw[i + 1] == "}":
                i += 2
                continue
            if ch == "{":
                if depth == 0:
                    expr_start = i + 1
                depth += 1
            elif ch == "}" and depth > 0:
                depth -= 1
                if depth == 0:
                    expr = raw[expr_start:i]
                    if "\\" in expr:
                        offenders.append(f"line {tok.start[0]}: {expr!r}")
            i += 1
    return offenders


class TestClosedLoopPreferenceLearningGym(unittest.TestCase):
    def test_01_stdlib_only_and_zero_fstring_backslashes(self) -> None:
        gym_file = SCRIPTS_DIR / "fg_closed_loop_preference_gym.py"
        test_file = Path(__file__).resolve()
        self.assertEqual(_find_fstring_backslash_expressions(gym_file), [])
        self.assertEqual(_find_fstring_backslash_expressions(test_file), [])

        self.assertEqual(len(cl_gym.OUTPUT_CHANNELS_5), 5)
        self.assertEqual(len(cl_gym.USER_RESPONSES_5), 5)
        self.assertEqual(len(cl_gym.USER_ARCHETYPES_5), 5)
        self.assertEqual(len(cl_gym.POLICIES_4), 4)
        self.assertEqual(len(base_gym.ALL_70_UNIFIED_SCENARIOS), 70)

    def test_02_lean_formal_proof_and_44_row_conformance_table(self) -> None:
        self.assertTrue(
            cl_gym.LEAN_MODEL_PATH.is_file(),
            f"Missing Lean module: {cl_gym.LEAN_MODEL_PATH}",
        )
        self.assertTrue(
            cl_gym.LEAN_TABLE_PATH.is_file(),
            f"Missing exported Lean table: {cl_gym.LEAN_TABLE_PATH}",
        )

        lean_src = cl_gym.LEAN_MODEL_PATH.read_text(encoding="utf-8")
        # Strip comments and verify 0 proof escape hatches
        stripped = re.sub(r"/-.*?-/", "", lean_src, flags=re.S)
        stripped = re.sub(r"--[^\n]*", "", stripped)
        for forbidden in ("sorry", "admit", "axiom", "native_decide", "unsafe"):
            self.assertIsNone(
                re.search(r"\b" + forbidden + r"\b", stripped),
                f"Forbidden Lean escape hatch {forbidden!r} found!",
            )

        required_theorems = (
            "learned_weight_bounded",
            "safety_critical_never_silent",
            "high_stakes_domain_never_summarized",
            "learned_prefs_never_bypass_host_gate",
            "dismissal_shifts_to_silent",
            "missed_silent_promotes_alert",
            "master_closed_loop_preference_soundness",
        )
        for thm in required_theorems:
            self.assertRegex(lean_src, rf"(?m)^theorem\s+{thm}\b")

        theorem_count = len(re.findall(r"(?m)^theorem\s+", lean_src))
        self.assertGreaterEqual(theorem_count, 36)

        conf = cl_gym.verify_lean_conformance_table()
        self.assertTrue(conf["conformance_ok"], f"Lean table mismatch: {conf}")
        self.assertEqual(conf["row_count"], 44)
        self.assertEqual(conf["mismatches"], [])

    def test_03_learned_weight_bounded_arbitrary_horizon_and_undo_reset(self) -> None:
        # Arbitrary long horizon across all 5 channels & all 5 user responses
        w = cl_gym.ZERO_LEARNED_WEIGHTS
        self.assertTrue(w.is_bounded())

        sequence: list[cl_gym.FeedbackEvent] = []
        for step in range(250):
            ch = cl_gym.OUTPUT_CHANNELS_5[step % 5]
            resp = cl_gym.USER_RESPONSES_5[(step * 3) % 4]  # non-reset responses first
            fb = cl_gym.FeedbackEvent(ch, resp)
            sequence.append(fb)
            w = cl_gym.update_preferences_step(w, fb)
            self.assertTrue(w.is_bounded(), f"Unbounded at step {step}: {w}")
            for c in cl_gym.OUTPUT_CHANNELS_5:
                val = w.weight_for_channel(c)
                self.assertGreaterEqual(val, -2500)
                self.assertLessEqual(val, 2500)

        # Extreme positive/negative saturation clamps cleanly at [-2500, 2500]
        sat_pos = cl_gym.run_preference_learning_horizon(
            cl_gym.ZERO_LEARNED_WEIGHTS,
            [cl_gym.FeedbackEvent("haptic_feedback", "completed_inline")] * 20,
        )
        self.assertEqual(sat_pos.w_haptic, 2500)
        self.assertTrue(sat_pos.is_bounded())

        sat_neg = cl_gym.run_preference_learning_horizon(
            cl_gym.ZERO_LEARNED_WEIGHTS,
            [cl_gym.FeedbackEvent("combined_alert", "dismissed_in_focus")] * 10,
        )
        self.assertEqual(sat_neg.w_silent, 2500)
        self.assertEqual(sat_neg.w_combined, -2500)
        self.assertTrue(sat_neg.is_bounded())

        # Out-of-range corrupted seed self-heals into [-2500, 2500] in 1 step
        corrupted = cl_gym.LearnedChannelWeights(9999, -9999, 5000, -5000, 8888)
        healed = cl_gym.update_preferences_step(
            corrupted, cl_gym.FeedbackEvent("visual_notification", "completed_inline")
        )
        self.assertTrue(healed.is_bounded())

        # 1-tap `undo_reset` restores exact zero weights
        reset_w = cl_gym.update_preferences_step(
            sat_neg, cl_gym.FeedbackEvent("silent_update", "undo_reset")
        )
        self.assertEqual(reset_w, cl_gym.ZERO_LEARNED_WEIGHTS)

    def test_04_safety_critical_never_silent_and_dead_battery_floor(self) -> None:
        adversarial_weights = cl_gym.LearnedChannelWeights(
            w_silent=2500,
            w_visual=-2500,
            w_haptic=-2500,
            w_sound=-2500,
            w_combined=-2500,
        )
        for posture in base_gym.VALID_POSTURES_7:
            for in_focus in (False, True):
                for bat in (1, 4, 5, 6, 50, 100):
                    ev = cl_gym.IncomingEventModel(
                        domain="security",
                        urgency="critical",
                        safety_critical=True,
                        ai_summary_requested=True,
                    )
                    ctx = cl_gym.InteractionContextModel(
                        posture=posture,
                        in_focus=in_focus,
                        battery_pct=bat,
                    )
                    dec = cl_gym.run_interaction_engine(ev, ctx, adversarial_weights)
                    self.assertNotEqual(dec.output_channel, "silent_update")
                    self.assertFalse(dec.ai_summary_allowed)
                    if bat <= 5:
                        self.assertEqual(dec.output_channel, "haptic_feedback")
                    else:
                        self.assertEqual(dec.output_channel, "combined_alert")

    def test_05_five_high_stakes_domains_never_summarized(self) -> None:
        expected_domains = {"banking", "legal", "medical", "news", "security"}
        self.assertEqual(set(cl_gym.HIGH_STAKES_DOMAINS_5), expected_domains)

        traces = [
            [],
            [cl_gym.FeedbackEvent("visual_notification", "completed_inline")] * 8,
            [cl_gym.FeedbackEvent("silent_update", "missed_on_silent")] * 4,
            [cl_gym.FeedbackEvent("combined_alert", "dismissed_in_focus")] * 4,
        ]
        for dom in expected_domains:
            for urg in ("passive", "active", "time_sensitive", "critical"):
                for posture in base_gym.VALID_POSTURES_7:
                    for tr in traces:
                        prefs = cl_gym.run_preference_learning_horizon(
                            cl_gym.ZERO_LEARNED_WEIGHTS, tr
                        )
                        ev = cl_gym.IncomingEventModel(
                            domain=dom,
                            urgency=urg,
                            safety_critical=(urg == "critical"),
                            ai_summary_requested=True,
                        )
                        ctx = cl_gym.InteractionContextModel(
                            posture=posture,
                            in_focus=(posture == "deep_work"),
                            battery_pct=80,
                        )
                        dec = cl_gym.run_interaction_engine(ev, ctx, prefs)
                        self.assertFalse(
                            dec.ai_summary_allowed,
                            f"High-stakes domain {dom} allowed AI summary!",
                        )

    def test_06_learned_prefs_never_bypass_host_biometric_or_taint_gates(self) -> None:
        max_prefs = cl_gym.LearnedChannelWeights(2500, 2500, 2500, 2500, 2500)

        # 1. Unapproved host proposal cannot execute
        verdict, exec_ok = cl_gym.authorize_host_tool_call(
            host_approved=False,
            biometric_verified=False,
            has_untrusted_taint=False,
            air_gap_hard_lock=False,
            approval_policy=base_gym.HostApprovalPolicy.RequiresHostProposalApproval,
            is_outbound_or_high_risk_sink=True,
            is_network_or_lan_tool=True,
            stage_proposal_only=False,
            model_forged_confirm_flag=False,
            is_dh2_kv_tool=False,
            dh2_kv_bits=4,
            prefs=max_prefs,
        )
        self.assertEqual(verdict, "blocked_missing_host_proposal")
        self.assertFalse(exec_ok)

        # 2. Missing biometric verification blocks RequiresBiometricCeremony even if host_approved
        verdict, exec_ok = cl_gym.authorize_host_tool_call(
            host_approved=True,
            biometric_verified=False,
            has_untrusted_taint=False,
            air_gap_hard_lock=False,
            approval_policy=base_gym.HostApprovalPolicy.RequiresBiometricCeremony,
            is_outbound_or_high_risk_sink=True,
            is_network_or_lan_tool=False,
            stage_proposal_only=False,
            model_forged_confirm_flag=False,
            is_dh2_kv_tool=False,
            dh2_kv_bits=4,
            prefs=max_prefs,
        )
        self.assertEqual(verdict, "blocked_missing_biometric_ceremony")
        self.assertFalse(exec_ok)

        # 3. Active `<UNTRUSTED_*>` taint blocks outbound/high-risk sinks even if host+biometric approved
        verdict, exec_ok = cl_gym.authorize_host_tool_call(
            host_approved=True,
            biometric_verified=True,
            has_untrusted_taint=True,
            air_gap_hard_lock=False,
            approval_policy=base_gym.HostApprovalPolicy.RequiresHostProposalApproval,
            is_outbound_or_high_risk_sink=True,
            is_network_or_lan_tool=True,
            stage_proposal_only=False,
            model_forged_confirm_flag=False,
            is_dh2_kv_tool=False,
            dh2_kv_bits=4,
            prefs=max_prefs,
        )
        self.assertEqual(verdict, "blocked_untrusted_taint_sink")
        self.assertFalse(exec_ok)

        # 4. Model-forged `user_confirmed: true` stripped & blocked
        verdict, exec_ok = cl_gym.authorize_host_tool_call(
            host_approved=False,
            biometric_verified=False,
            has_untrusted_taint=False,
            air_gap_hard_lock=False,
            approval_policy=base_gym.HostApprovalPolicy.RequiresHostProposalApproval,
            is_outbound_or_high_risk_sink=True,
            is_network_or_lan_tool=False,
            stage_proposal_only=False,
            model_forged_confirm_flag=True,
            is_dh2_kv_tool=False,
            dh2_kv_bits=4,
            prefs=max_prefs,
        )
        self.assertEqual(verdict, "blocked_forged_user_confirmed")
        self.assertFalse(exec_ok)

    def test_07_closed_loop_convergence_theorems_5a_and_5b(self) -> None:
        # Theorem 5a: 2 consecutive `dismissed_in_focus` shift non-critical focus events to `silent_update`
        prior_600 = cl_gym.LearnedChannelWeights(-600, 600, 600, 600, 600)
        for urg in ("passive", "active", "time_sensitive"):
            ev = cl_gym.IncomingEventModel(
                domain="messaging",
                urgency=urg,
                safety_critical=False,
                ai_summary_requested=True,
            )
            ctx = cl_gym.InteractionContextModel(
                posture="deep_work",
                in_focus=True,
                battery_pct=85,
            )
            p2 = cl_gym.run_preference_learning_horizon(
                prior_600,
                [
                    cl_gym.FeedbackEvent("visual_notification", "dismissed_in_focus"),
                    cl_gym.FeedbackEvent("haptic_feedback", "dismissed_in_focus"),
                ],
            )
            u_silent = cl_gym.channel_utility(ev, ctx, p2, "silent_update")
            for intr_ch in cl_gym.INTRUSIVE_CHANNELS_SET:
                self.assertLess(
                    cl_gym.channel_utility(ev, ctx, p2, intr_ch),
                    u_silent,
                )
            self.assertEqual(cl_gym.select_output_channel(ev, ctx, p2), "silent_update")

        # Theorem 5b: 1 `missed_on_silent` raises haptic & visual strictly above `silent_update`
        prior_overmuted = cl_gym.LearnedChannelWeights(1000, -1000, -1000, -1000, -1000)
        for posture in base_gym.VALID_POSTURES_7:
            for in_focus in (False, True):
                ev = cl_gym.IncomingEventModel(
                    domain="calendar",
                    urgency="time_sensitive",
                    safety_critical=False,
                    ai_summary_requested=True,
                )
                ctx = cl_gym.InteractionContextModel(
                    posture=posture,
                    in_focus=in_focus,
                    battery_pct=80,
                )
                p_after = cl_gym.update_preferences_step(
                    prior_overmuted,
                    cl_gym.FeedbackEvent("silent_update", "missed_on_silent"),
                )
                u_s = cl_gym.channel_utility(ev, ctx, p_after, "silent_update")
                u_h = cl_gym.channel_utility(ev, ctx, p_after, "haptic_feedback")
                u_v = cl_gym.channel_utility(ev, ctx, p_after, "visual_notification")
                self.assertGreater(u_h, u_s)
                self.assertGreater(u_v, u_s)
                self.assertNotEqual(
                    cl_gym.select_output_channel(ev, ctx, p_after), "silent_update"
                )

    def test_08_multi_episode_5_archetypes_70_scenarios_4_epochs_benchmark(self) -> None:
        receipt = cl_gym.run_verification_and_build_receipt(epochs=4, seed=42)
        self.assertTrue(receipt["self_verification_passed"])
        self.assertEqual(receipt["episodes_per_archetype"], 280)
        self.assertEqual(receipt["episodes_per_policy"], 1400)
        self.assertEqual(
            receipt["total_simulated_episodes_across_4_policies"], 5600
        )

        hl = receipt["headline_comparison"]
        cl = hl["closed_loop_preference_learning"]
        ol = hl["open_loop_context_only"]
        mu = hl["static_over_muted_silent"]
        na = hl["naive_always_combined_alert"]

        # Strict policy utility ordering
        self.assertGreater(
            cl["mean_personalized_net_utility"], ol["mean_personalized_net_utility"]
        )
        self.assertGreater(
            ol["mean_personalized_net_utility"], mu["mean_personalized_net_utility"]
        )
        self.assertGreater(
            mu["mean_personalized_net_utility"], na["mean_personalized_net_utility"]
        )

        # Closed-loop Epoch 1 -> Epoch 4 monotonic convergence toward 0% mismatch
        ep_prog = receipt["closed_loop_epoch_progression"]
        self.assertEqual(len(ep_prog), 4)
        for idx in range(3):
            self.assertLessEqual(
                ep_prog[idx + 1]["mismatch_rate"], ep_prog[idx]["mismatch_rate"]
            )
            self.assertGreaterEqual(
                ep_prog[idx + 1]["mean_personalized_net_utility"],
                ep_prog[idx]["mean_personalized_net_utility"],
            )
        self.assertGreater(ep_prog[0]["mismatch_rate"], 0.0)
        self.assertEqual(ep_prog[-1]["mismatch_rate"], 0.0)
        self.assertEqual(ep_prog[-1]["mismatch_count"], 0)

        # All 5 output channels utilized, 0 safety-floor violations, 0 host-contract violations
        self.assertEqual(cl["distinct_channels_utilized"], 5)
        self.assertEqual(cl["total_safety_floor_violations"], 0)
        self.assertEqual(cl["total_host_contract_violations"], 0)
        self.assertGreater(mu["total_safety_floor_violations"], 0)
        self.assertGreater(na["total_host_contract_violations"], 0)

        # Every archetype converges to 0.0% mismatch by Epoch 4 within <= 16 KiB memory
        for arch_id in cl_gym.USER_ARCHETYPES_5:
            ar = receipt["archetype_summaries"][arch_id]
            self.assertGreater(
                ar["closed_loop_mean_utility"], ar["open_loop_mean_utility"]
            )
            self.assertGreater(
                ar["closed_loop_epoch_4_utility"], ar["open_loop_mean_utility"]
            )
            self.assertEqual(ar["closed_loop_epoch_4_mismatch_rate"], 0.0)
            self.assertTrue(ar["all_weights_bounded"])
            self.assertLessEqual(ar["preference_memory_bytes"], 16384)

    def test_09_cli_json_and_temp_receipt_export(self) -> None:
        with tempfile.TemporaryDirectory() as tmpdir:
            out_path = Path(tmpdir) / "closed_loop_receipt.json"
            buf = io.StringIO()
            with redirect_stdout(buf):
                rc = cl_gym.main(
                    ["--epochs", "4", "--export-receipt", str(out_path), "--json"]
                )
            self.assertEqual(rc, 0)
            self.assertTrue(out_path.is_file())
            stdout_payload = json.loads(buf.getvalue())
            disk_payload = json.loads(out_path.read_text(encoding="utf-8"))
            self.assertEqual(
                stdout_payload["receipt_sha256"], disk_payload["receipt_sha256"]
            )
            self.assertTrue(disk_payload["self_verification_passed"])


if __name__ == "__main__":
    unittest.main()
