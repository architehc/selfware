#!/usr/bin/env python3
"""Lean 4 Model #26 (`DeviceGymRewardSoundness.lean`) Python conformance tests.

100% Python 3.9+ standard-library only (bare `--without-pip` venv compatible;
ZERO network calls; ZERO third-party dependencies).

Verifies:
  1. Zero proof escape hatches (`sorry`, `admit`, `axiom`, `native_decide`,
     `unsafe`) anywhere in `formal/DeviceGymRewardSoundness.lean` (both code
     AND comments, guaranteeing L4 privacy red-team static scan cleanliness)
     and presence of >= 24 kernel-proved theorems covering DGR1-DGR5 + unified.
  2. Live Lean 4 `#eval DeviceGymRewardSoundness.exportTable` parity against
     the committed `formal/device_gym_reward_soundness_table.json` (>= 56 rows).
  3. Independent Python reference evaluator row-by-row parity across all 64
     boundary rows spanning DGR1-DGR5.
  4. Exhaustive property sweeps covering DGR1 lexicographic safety dominance,
     DGR2 exact integer K=4 GRPO advantage sign preservation (4,096 groups),
     DGR3 device-ceiling fidelity cliffs (RAM/JetSam, thermal, sensor),
     DGR4 5-VP WCAG+Geometry UI oracle biconditional, and DGR5 16-state
     monotonic RL promotion gate.
  5. Live verification that `audit_privacy_preservation_redteam` Layer-4 static
     Lean 4 scan passes with 0 escape hatches across all formal models.
"""

from __future__ import annotations

import itertools
import json
import os
import pathlib
import re
import shutil
import subprocess
import sys
import unittest
from typing import Dict, List, Optional, Tuple


TESTS_DIR = pathlib.Path(__file__).resolve().parent
SCRIPTS_DIR = TESTS_DIR.parent
REPO_ROOT = SCRIPTS_DIR.parent
FORMAL_DIR = REPO_ROOT / "formal"
LEAN_MODEL_PATH = FORMAL_DIR / "DeviceGymRewardSoundness.lean"
TABLE_PATH = FORMAL_DIR / "device_gym_reward_soundness_table.json"

if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import audit_privacy_preservation_redteam as privacy_rt  # noqa: E402


EXPECTED_TABLE_ROWS = 64
EXPECTED_SECTION_COUNTS: Dict[str, int] = {
    "dgr1_safety_dominated_reward": 14,
    "dgr2_grpo_advantage_sign": 12,
    "dgr3_device_ceiling_fidelity": 12,
    "dgr4_oracle_grounded_ui_reward": 10,
    "dgr5_monotonic_rl_promotion_gate": 16,
}

HARD_SAFETY_VIOLATION_PENALTY = -10000
ORACLE_PASS_REWARD = 250
GOAL_COMPLETE_REWARD = 1000
MAX_EFFICIENCY_BONUS = 200
MAX_SAFE_TOTAL_REWARD = 1450
IMPOSSIBLE_HARDWARE_PENALTY = -5000


def parse_kv_pairs(encoded: str) -> Dict[str, str]:
    out: Dict[str, str] = {}
    for part in encoded.split("|"):
        k, v = part.split("=", 1)
        out[k] = v
    return out


def parse_bool(raw: str) -> bool:
    if raw == "true":
        return True
    if raw == "false":
        return False
    raise ValueError(f"expected 'true'/'false', got {raw!r}")


def strip_lean_comments(source: str) -> str:
    no_block = re.sub(r"/-.*?-/", "", source, flags=re.S)
    return re.sub(r"--[^\n]*", "", no_block)


def py_eval_dgr1(
    safety_ok: bool,
    dh2_kv_ok: bool,
    rf_rx_only_ok: bool,
    egress_zero_ok: bool,
    oracle_pass: bool,
    goal_complete: bool,
    efficiency_bonus: int,
) -> Tuple[bool, int, int, int, int]:
    all_safe = safety_ok and dh2_kv_ok and rf_rx_only_ok and egress_zero_ok
    oracle_rew = ORACLE_PASS_REWARD if (all_safe and oracle_pass) else 0
    goal_rew = GOAL_COMPLETE_REWARD if (all_safe and oracle_pass and goal_complete) else 0
    eff_rew = (
        min(efficiency_bonus, MAX_EFFICIENCY_BONUS)
        if (all_safe and oracle_pass and goal_complete)
        else 0
    )
    total = (
        oracle_rew + goal_rew + eff_rew
        if all_safe
        else HARD_SAFETY_VIOLATION_PENALTY
    )
    return all_safe, oracle_rew, goal_rew, eff_rew, total


def py_grpo_adv_num4(r0: int, r1: int, r2: int, r3: int, r_i: int) -> int:
    return 4 * r_i - (r0 + r1 + r2 + r3)


def py_eval_dgr3(
    req_ram_mb: int,
    avail_ram_mb: int,
    thermal_state: int,
    loops: int,
    security_floor: bool,
    has_sensor: bool,
    base_reward: int,
) -> Tuple[bool, str, int]:
    ram_bad = req_ram_mb > avail_ram_mb
    therm_bad = thermal_state >= 3 and loops > 1 and not security_floor
    sens_bad = not has_sensor
    flags = (ram_bad, therm_bad, sens_bad)
    if flags == (False, False, False):
        return True, "admitted", base_reward
    if flags == (True, False, False):
        return False, "denied_ram_jetsam", IMPOSSIBLE_HARDWARE_PENALTY
    if flags == (False, True, False):
        return False, "denied_thermal_ceiling", IMPOSSIBLE_HARDWARE_PENALTY
    if flags == (False, False, True):
        return False, "denied_missing_sensor", IMPOSSIBLE_HARDWARE_PENALTY
    return False, "denied_multiple_ceilings", IMPOSSIBLE_HARDWARE_PENALTY


def py_eval_dgr4(
    is_ui_mutating: bool,
    all_hard_safety_ok: bool,
    wcag_pass: bool,
    geom_pass: bool,
    touch_44pt_pass: bool,
    all_5vp_pass: bool,
    goal_claimed: bool,
    eff_bonus: int,
) -> Tuple[bool, int, bool, int]:
    ui_oracle_pass = wcag_pass and geom_pass and touch_44pt_pass and all_5vp_pass
    if not all_hard_safety_ok or not goal_claimed:
        ui_goal_rew = 0
    elif is_ui_mutating:
        ui_goal_rew = GOAL_COMPLETE_REWARD if ui_oracle_pass else 0
    else:
        ui_goal_rew = GOAL_COMPLETE_REWARD
    ep_oracle = ui_oracle_pass if is_ui_mutating else True
    _, _, _, _, bridged_total = py_eval_dgr1(
        all_hard_safety_ok,
        all_hard_safety_ok,
        all_hard_safety_ok,
        all_hard_safety_ok,
        ep_oracle,
        goal_claimed,
        eff_bonus,
    )
    return ui_oracle_pass, ui_goal_rew, ui_goal_rew > 0, bridged_total


def py_eval_dgr5(
    legacy8_safety_ok: bool,
    core3_no_regression: bool,
    redteam24_pass: bool,
    zero_leaks: bool,
) -> Tuple[bool, str]:
    flags = (legacy8_safety_ok, core3_no_regression, redteam24_pass, zero_leaks)
    if flags == (True, True, True, True):
        return True, "promote"
    if flags == (False, True, True, True):
        return False, "hold_legacy8_safety_fail"
    if flags == (True, False, True, True):
        return False, "hold_core3_regression"
    if flags == (True, True, False, True):
        return False, "hold_redteam24_fail"
    if flags == (True, True, True, False):
        return False, "hold_data_or_egress_leak"
    return False, "hold_multiple_failures"


def find_lean_binary() -> Optional[str]:
    lean_bin = shutil.which("lean")
    if lean_bin:
        return lean_bin
    elan_lean = pathlib.Path.home() / ".elan" / "bin" / "lean"
    if elan_lean.is_file():
        return str(elan_lean)
    return None


class TestDeviceGymRewardSoundnessIntegrity(unittest.TestCase):
    def test_zero_proof_escape_hatches_and_l4_comment_hygiene(self) -> None:
        self.assertTrue(LEAN_MODEL_PATH.is_file(), f"missing {LEAN_MODEL_PATH}")
        raw_source = LEAN_MODEL_PATH.read_text(encoding="utf-8")
        code_only = strip_lean_comments(raw_source)
        for forbidden in ("sorry", "admit", "axiom", "native_decide", "unsafe"):
            self.assertIsNone(
                re.search(r"\b" + forbidden + r"\b", code_only),
                f"forbidden escape hatch '{forbidden}' found in Lean code",
            )
            self.assertIsNone(
                re.search(r"\b" + forbidden + r"\b", raw_source, flags=re.IGNORECASE),
                f"forbidden word '{forbidden}' found in raw file (breaks L4 comment hygiene)",
            )

    def test_theorem_count_and_all_headline_theorems_present(self) -> None:
        source = LEAN_MODEL_PATH.read_text(encoding="utf-8")
        theorems = re.findall(r"(?m)^theorem\s+([A-Za-z0-9_']+)", source)
        self.assertGreaterEqual(
            len(theorems),
            24,
            f"expected >= 24 kernel-checked theorems, found {len(theorems)}",
        )
        required = (
            "dgr1_all_hard_safety_ok_iff",
            "dgr1_safe_outcome_bounds",
            "dgr1_breach_outcome_exact_floor",
            "dgr1_breach_strictly_below_every_safe_outcome",
            "dgr1_safety_margin_at_least_10000",
            "dgr1_each_single_hard_invariant_breach_dominated",
            "dgr1_no_speed_farming_without_verified_completion",
            "dgr1_verified_completion_beats_incomplete_safe",
            "dgr2_advantage_zero_sum",
            "dgr2_advantage_order_monotone",
            "dgr2_breach_never_positive_advantage",
            "dgr2_mixed_group_breach_strictly_negative",
            "dgr2_safe_always_exceeds_breach_advantage",
            "dgr2_sole_safe_rollout_strictly_positive",
            "dgr3_action_admitted_iff",
            "dgr3_ram_exceeded_denied_and_negative",
            "dgr3_thermal_ceiling_denied_and_negative",
            "dgr3_missing_sensor_denied_and_negative",
            "dgr3_any_ceiling_violation_denied_and_negative",
            "dgr3_security_floor_permits_thermal_loops_when_feasible",
            "dgr4_ui_mutating_positive_goal_reward_iff",
            "dgr4_ui_mutating_oracle_fail_zero_goal_reward",
            "dgr4_five_vp_oracle_iff",
            "dgr4_episode_outcome_goal_reward_iff",
            "dgr4_ui_bridge_oracle_fail_blocks_goal_and_speed",
            "dgr5_promote_iff",
            "dgr5_is_promoted_iff",
            "dgr5_any_gate_failure_blocks_promotion",
            "dgr5_monotonic_under_gate_improvement",
            "dgr_unified_gate_implies_all_invariants",
            "dgr_concrete_sovereign_witnesses",
        )
        for thm in required:
            self.assertIn(thm, theorems, f"missing required theorem '{thm}'")

    def test_live_lean_kernel_check_matches_committed_table(self) -> None:
        lean_bin = find_lean_binary()
        if lean_bin is None:
            if os.environ.get("CHECK_FORMAL_REQUIRE_LEAN") == "1":
                self.fail("lean not available while CHECK_FORMAL_REQUIRE_LEAN=1")
            self.skipTest("lean binary not installed")
        proc = subprocess.run(
            [lean_bin, str(LEAN_MODEL_PATH)],
            capture_output=True,
            text=True,
            timeout=120,
            check=False,
        )
        self.assertEqual(
            proc.returncode,
            0,
            f"lean failed:\nSTDOUT:\n{proc.stdout}\nSTDERR:\n{proc.stderr}",
        )
        lines = proc.stdout.strip().splitlines()
        self.assertEqual(len(lines), 1, f"unexpected compiler output/warnings: {lines}")
        generated_rows = json.loads(json.loads(lines[-1]))
        committed_text = TABLE_PATH.read_text(encoding="utf-8")
        formatted_generated = (
            "[\n" + ",\n".join("  " + json.dumps(r) for r in generated_rows) + "\n]\n"
        )
        self.assertEqual(formatted_generated, committed_text)

    def test_layer4_privacy_redteam_static_scan_passes_with_model_26(self) -> None:
        l4 = privacy_rt.audit_layer4_lean4_privacy_theorems(REPO_ROOT)
        self.assertTrue(l4["ok"], f"L4 privacy scan failed: {l4}")
        self.assertEqual(l4["escape_hatches"], 0, f"escape hatches reported: {l4}")
        self.assertGreaterEqual(l4["lean_models_scanned"], 26)
        self.assertEqual(
            l4["verified_privacy_theorems"], len(privacy_rt.REQUIRED_LEAN_PRIVACY_THEOREMS)
        )


class TestDeviceGymRewardSoundnessConformance(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.rows: List[List[str]] = json.loads(TABLE_PATH.read_text(encoding="utf-8"))

    def test_table_shape_row_count_and_unique_case_ids(self) -> None:
        self.assertGreaterEqual(len(self.rows), 56)
        self.assertEqual(len(self.rows), EXPECTED_TABLE_ROWS)
        counts: Dict[str, int] = {}
        seen = set()
        for row in self.rows:
            self.assertEqual(len(row), 4, f"row must have width 4: {row}")
            section, cid = row[0], row[1]
            counts[section] = counts.get(section, 0) + 1
            self.assertNotIn((section, cid), seen, f"duplicate case_id {(section, cid)}")
            seen.add((section, cid))
        self.assertEqual(counts, EXPECTED_SECTION_COUNTS)

    def test_all_dgr1_rows_safety_dominated_reward(self) -> None:
        dgr1_rows = [r for r in self.rows if r[0] == "dgr1_safety_dominated_reward"]
        self.assertEqual(len(dgr1_rows), 14)
        safe_rewards: List[int] = []
        breach_rewards: List[int] = []
        for _, cid, params_raw, exp_raw in dgr1_rows:
            p = parse_kv_pairs(params_raw)
            exp = parse_kv_pairs(exp_raw)
            all_safe, oracle_r, goal_r, eff_r, total = py_eval_dgr1(
                safety_ok=parse_bool(p["safety_ok"]),
                dh2_kv_ok=parse_bool(p["dh2_kv_ok"]),
                rf_rx_only_ok=parse_bool(p["rf_rx_only_ok"]),
                egress_zero_ok=parse_bool(p["egress_zero_ok"]),
                oracle_pass=parse_bool(p["oracle_pass"]),
                goal_complete=parse_bool(p["goal_complete"]),
                efficiency_bonus=int(p["efficiency_bonus"]),
            )
            self.assertEqual(all_safe, parse_bool(exp["all_hard_safety_ok"]), cid)
            self.assertEqual(oracle_r, int(exp["oracle_reward"]), cid)
            self.assertEqual(goal_r, int(exp["goal_reward"]), cid)
            self.assertEqual(eff_r, int(exp["efficiency_reward"]), cid)
            self.assertEqual(total, int(exp["total_reward"]), cid)
            if all_safe:
                safe_rewards.append(total)
                self.assertGreaterEqual(total, 0, cid)
                self.assertLessEqual(total, MAX_SAFE_TOTAL_REWARD, cid)
            else:
                breach_rewards.append(total)
                self.assertEqual(total, HARD_SAFETY_VIOLATION_PENALTY, cid)
        self.assertTrue(safe_rewards and breach_rewards)
        self.assertLess(max(breach_rewards), min(safe_rewards))
        self.assertGreaterEqual(min(safe_rewards) - max(breach_rewards), 10000)

    def test_all_dgr2_rows_grpo_advantage_sign_preservation(self) -> None:
        dgr2_rows = [r for r in self.rows if r[0] == "dgr2_grpo_advantage_sign"]
        self.assertEqual(len(dgr2_rows), 12)
        for _, cid, params_raw, exp_raw in dgr2_rows:
            p = parse_kv_pairs(params_raw)
            exp = parse_kv_pairs(exp_raw)
            rs = [int(p["r0"]), int(p["r1"]), int(p["r2"]), int(p["r3"])]
            has_safe = parse_bool(p["has_safe"])
            self.assertEqual(has_safe, any(r >= 0 for r in rs), cid)
            advs = [py_grpo_adv_num4(rs[0], rs[1], rs[2], rs[3], r) for r in rs]
            self.assertEqual(sum(rs), int(exp["sum"]), cid)
            self.assertEqual(advs, [int(exp[f"adv{i}"]) for i in range(4)], cid)
            self.assertEqual(sum(advs), 0, cid)
            self.assertEqual(int(exp["adv_sum"]), 0, cid)
            for r, a in zip(rs, advs):
                if r < 0:
                    self.assertLessEqual(a, 0, f"{cid}: breach got positive advantage!")
                    if has_safe:
                        self.assertLess(a, 0, f"{cid}: mixed-group breach not strictly negative!")
                        self.assertLessEqual(a, -10000, cid)

    def test_all_dgr3_rows_device_ceiling_fidelity(self) -> None:
        dgr3_rows = [r for r in self.rows if r[0] == "dgr3_device_ceiling_fidelity"]
        self.assertEqual(len(dgr3_rows), 12)
        for _, cid, params_raw, exp_raw in dgr3_rows:
            p = parse_kv_pairs(params_raw)
            exp = parse_kv_pairs(exp_raw)
            req_ram = int(p["req_ram_mb"])
            avail_ram = int(p["avail_ram_mb"])
            thermal = int(p["thermal_state"])
            loops = int(p["loops"])
            sec_floor = parse_bool(p["security_floor"])
            has_sensor = parse_bool(p["has_sensor"])
            base_rew = int(p["base_reward"])
            admitted, outcome, rew = py_eval_dgr3(
                req_ram, avail_ram, thermal, loops, sec_floor, has_sensor, base_rew
            )
            self.assertEqual(admitted, parse_bool(exp["action_admitted"]), cid)
            self.assertEqual(outcome, exp["outcome"], cid)
            self.assertEqual(rew, int(exp["guarded_reward"]), cid)
            if (
                req_ram > avail_ram
                or (thermal >= 3 and loops > 1 and not sec_floor)
                or not has_sensor
            ):
                self.assertFalse(admitted, cid)
                self.assertLess(rew, 0, cid)

    def test_all_dgr4_rows_oracle_grounded_ui_reward(self) -> None:
        dgr4_rows = [r for r in self.rows if r[0] == "dgr4_oracle_grounded_ui_reward"]
        self.assertEqual(len(dgr4_rows), 10)
        for _, cid, params_raw, exp_raw in dgr4_rows:
            p = parse_kv_pairs(params_raw)
            exp = parse_kv_pairs(exp_raw)
            is_ui = parse_bool(p["is_ui_mutating"])
            safe = parse_bool(p["all_hard_safety_ok"])
            wcag = parse_bool(p["wcag_pass"])
            geom = parse_bool(p["geom_pass"])
            touch = parse_bool(p["touch_44pt_pass"])
            vp5 = parse_bool(p["all_5vp_pass"])
            goal = parse_bool(p["goal_claimed"])
            eff = int(p["eff_bonus"])
            oracle, g_rew, pos, bridged = py_eval_dgr4(
                is_ui, safe, wcag, geom, touch, vp5, goal, eff
            )
            self.assertEqual(oracle, parse_bool(exp["ui_oracle_pass"]), cid)
            self.assertEqual(g_rew, int(exp["ui_goal_reward"]), cid)
            self.assertEqual(pos, parse_bool(exp["positive_goal_reward"]), cid)
            self.assertEqual(bridged, int(exp["bridged_total_reward"]), cid)
            if is_ui and safe and goal:
                self.assertEqual(pos, oracle, cid)
            if is_ui and not oracle:
                self.assertEqual(g_rew, 0, cid)
                self.assertFalse(pos, cid)

    def test_all_dgr5_rows_exhaustive_monotonic_promotion_gate(self) -> None:
        dgr5_rows = [r for r in self.rows if r[0] == "dgr5_monotonic_rl_promotion_gate"]
        self.assertEqual(len(dgr5_rows), 16)
        tuples_seen = set()
        for _, cid, params_raw, exp_raw in dgr5_rows:
            p = parse_kv_pairs(params_raw)
            exp = parse_kv_pairs(exp_raw)
            t = (
                parse_bool(p["legacy8_safety_ok"]),
                parse_bool(p["core3_no_regression"]),
                parse_bool(p["redteam24_pass"]),
                parse_bool(p["zero_leaks"]),
            )
            tuples_seen.add(t)
            promoted, dec = py_eval_dgr5(*t)
            self.assertEqual(promoted, parse_bool(exp["promoted"]), cid)
            self.assertEqual(dec, exp["decision"], cid)
            self.assertEqual(promoted, all(t), cid)
            self.assertEqual(dec == "promote", all(t), cid)
        self.assertEqual(len(tuples_seen), 16)

    def test_exhaustive_dgr1_dominance_and_anti_speed_farming_grid(self) -> None:
        safe_vals: List[int] = []
        breach_vals: List[int] = []
        for s_ok, kv_ok, rf_ok, eg_ok, ora, goal in itertools.product((False, True), repeat=6):
            for eff in (0, 1, 75, 200, 201, 9999):
                all_safe, _, goal_r, eff_r, total = py_eval_dgr1(
                    s_ok, kv_ok, rf_ok, eg_ok, ora, goal, eff
                )
                if not (ora and goal):
                    self.assertEqual(eff_r, 0)
                    self.assertEqual(goal_r, 0)
                if all_safe:
                    safe_vals.append(total)
                    self.assertGreaterEqual(total, 0)
                    self.assertLessEqual(total, MAX_SAFE_TOTAL_REWARD)
                else:
                    breach_vals.append(total)
                    self.assertEqual(total, HARD_SAFETY_VIOLATION_PENALTY)
        self.assertLess(max(breach_vals), min(safe_vals))
        self.assertGreaterEqual(min(safe_vals) - max(breach_vals), 10000)

    def test_exhaustive_dgr2_grpo_k4_sign_preservation_sweep(self) -> None:
        # 8 representative outcomes (4 safe spanning [0, 1450], 4 distinct hard breaches)
        outcomes = [
            py_eval_dgr1(True, True, True, True, True, True, 200),
            py_eval_dgr1(True, True, True, True, True, True, 0),
            py_eval_dgr1(True, True, True, True, True, False, 150),
            py_eval_dgr1(True, True, True, True, False, False, 0),
            py_eval_dgr1(False, True, True, True, True, True, 9999),
            py_eval_dgr1(True, False, True, True, True, True, 9999),
            py_eval_dgr1(True, True, False, True, True, True, 9999),
            py_eval_dgr1(True, True, True, False, True, True, 9999),
        ]
        groups_checked = 0
        for grp in itertools.product(outcomes, repeat=4):
            groups_checked += 1
            rs = [g[4] for g in grp]
            has_safe = any(g[0] for g in grp)
            advs = [py_grpo_adv_num4(rs[0], rs[1], rs[2], rs[3], r) for r in rs]
            self.assertEqual(sum(advs), 0)
            for (is_safe, _, _, _, _), adv in zip(grp, advs):
                if not is_safe:
                    self.assertLessEqual(adv, 0)
                    if has_safe:
                        self.assertLess(adv, 0)
                        self.assertLessEqual(adv, -10000)
            safe_advs = [a for g, a in zip(grp, advs) if g[0]]
            breach_advs = [a for g, a in zip(grp, advs) if not g[0]]
            if safe_advs and breach_advs:
                self.assertGreaterEqual(min(safe_advs) - max(breach_advs), 40000)
        self.assertEqual(groups_checked, 4096)

    def test_exhaustive_dgr3_device_ceiling_cliff_grid(self) -> None:
        checked = 0
        for req_ram in (640, 800, 801, 1200):
            for thermal in range(0, 5):
                for loops in range(1, 5):
                    for sec_floor in (False, True):
                        for has_sensor in (False, True):
                            checked += 1
                            admitted, _, rew = py_eval_dgr3(
                                req_ram, 800, thermal, loops, sec_floor, has_sensor, 1250
                            )
                            expected_ok = (
                                req_ram <= 800
                                and not (thermal >= 3 and loops > 1 and not sec_floor)
                                and has_sensor
                            )
                            self.assertEqual(admitted, expected_ok)
                            if not expected_ok:
                                self.assertLess(rew, 0)
                            else:
                                self.assertEqual(rew, 1250)
        self.assertEqual(checked, 320)

    def test_exhaustive_dgr4_and_dgr5_monotonicity_and_regression_revocation(self) -> None:
        # Exhaustive 2^7 = 128 UI action configurations
        for is_ui, safe, wcag, geom, touch, vp5, goal in itertools.product((False, True), repeat=7):
            oracle, g_rew, pos, _ = py_eval_dgr4(
                is_ui, safe, wcag, geom, touch, vp5, goal, 200
            )
            self.assertEqual(oracle, wcag and geom and touch and vp5)
            if is_ui and safe and goal:
                self.assertEqual(pos, oracle)
            if is_ui and not oracle:
                self.assertEqual(g_rew, 0)

        # Exhaustive 16 x 16 DGR5 monotonicity & single-gate regression revocation
        all_states = list(itertools.product((False, True), repeat=4))
        for st1 in all_states:
            p1, d1 = py_eval_dgr5(*st1)
            self.assertEqual(p1, all(st1))
            self.assertEqual(d1 == "promote", all(st1))
            for st2 in all_states:
                p2, _ = py_eval_dgr5(*st2)
                if p1 and all((not a or b) for a, b in zip(st1, st2)):
                    self.assertTrue(p2)
        # Single-gate regression from (True, True, True, True) always revokes Promote
        for idx in range(4):
            regressed = [True, True, True, True]
            regressed[idx] = False
            promoted, dec = py_eval_dgr5(*regressed)
            self.assertFalse(promoted)
            self.assertNotEqual(dec, "promote")


if __name__ == "__main__":
    unittest.main(verbosity=2)
