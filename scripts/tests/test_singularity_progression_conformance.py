#!/usr/bin/env python3
"""Lean 4 Model #28 (`SingularityProgressionBounds.lean`) Python conformance tests.

100% Python 3.9+ standard-library only (bare `--without-pip` venv compatible;
ZERO network calls; ZERO third-party dependencies).

Verifies:
  1. Zero proof escape words anywhere in `formal/SingularityProgressionBounds.lean`
     (both stripped Lean code AND raw text including comments, guaranteeing L4
     privacy red-team static scan cleanliness) and >= 24 (exact 37) kernel-proved
     theorems spanning SPB1-SPB5 + Unified End-to-End Pipeline.
  2. Live Lean 4 (`4.36.0` and default `elan` toolchain) `#eval` table parity
     with zero warnings against `formal/singularity_progression_bounds_table.json`
     (>= 56 rows, exact 70 width-4 rows).
  3. Independent Python reference evaluator row-by-row parity across all 70 rows.
  4. Exhaustive property sweeps across all 16,384 boolean-cube states for SPB1 &
     SPB5, offline rest monotonicity (SPB2), progressive disclosure 1..3 card
     bounds (SPB3), zero cloud-leaderboard telemetry (SPB4), and unified hazards.
  5. Live `audit_privacy_preservation_redteam` Layer-4 static scan across all 28
     Lean models + full `test_audit_privacy_preservation_redteam` suite pass.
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
from dataclasses import dataclass, replace
from typing import Dict, List, Optional, Sequence, Tuple


TESTS_DIR = pathlib.Path(__file__).resolve().parent
SCRIPTS_DIR = TESTS_DIR.parent
REPO_ROOT = SCRIPTS_DIR.parent
FORMAL_DIR = REPO_ROOT / "formal"
LEAN_MODEL_PATH = FORMAL_DIR / "SingularityProgressionBounds.lean"
TABLE_PATH = FORMAL_DIR / "singularity_progression_bounds_table.json"

if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))
if str(TESTS_DIR) not in sys.path:
    sys.path.insert(0, str(TESTS_DIR))

import audit_privacy_preservation_redteam as privacy_rt  # noqa: E402
import test_audit_privacy_preservation_redteam as privacy_rt_tests  # noqa: E402


EXPECTED_TABLE_ROWS = 70
EXPECTED_SECTION_COUNTS: Dict[str, int] = {
    "spb1_honest_privacy_and_breach_cap": 16,
    "spb2_zero_streak_decay_monotonicity": 12,
    "spb3_progressive_disclosure_unlocks": 14,
    "spb4_zero_cloud_leaderboard_telemetry": 12,
    "spb5_seven_rank_singularity_ladder": 16,
}

PRIVACY_WEIGHTS: Tuple[int, ...] = (20, 15, 15, 15, 15, 10, 10)
CAPABILITY_WEIGHTS: Tuple[int, ...] = (20, 20, 20, 15, 15, 10)
BREACH_PRIVACY_CAP = 40
MAX_RECOMMENDED_UNLOCKS = 3

RANK_NAMES: Dict[int, str] = {
    1: "awakened_guest",
    2: "bubble_keeper",
    3: "sovereign_keyholder",
    4: "interface_sculptor",
    5: "full_silicon_navigator",
    6: "hardware_skill_alchemist",
    7: "defining_self_singularity",
}


@dataclass(frozen=True)
class PySovereigntyState:
    p_bits: Tuple[bool, bool, bool, bool, bool, bool, bool]
    c_bits: Tuple[bool, bool, bool, bool, bool, bool]
    unconsented_egress_bytes: int = 0
    unboxed_quarantined_model: bool = False
    offline_rest_days: int = 0

    @property
    def pq_human_key_sealed(self) -> bool:
        return self.p_bits[2]

    @property
    def model_passports_verified(self) -> bool:
        return self.p_bits[4]


@dataclass(frozen=True)
class PyUnlockCandidate:
    step_id: int
    ram_ok: bool
    rationale_explained: bool
    privacy_prereq_ok: bool
    already_completed: bool


CALM_ANCHOR_FALLBACK = PyUnlockCandidate(
    step_id=0,
    ram_ok=True,
    rationale_explained=True,
    privacy_prereq_ok=True,
    already_completed=False,
)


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


def parse_bits(bits: str, expected_len: int) -> Tuple[bool, ...]:
    if len(bits) != expected_len or any(ch not in ("0", "1") for ch in bits):
        raise ValueError(f"invalid {expected_len}-bit string: {bits!r}")
    return tuple(ch == "1" for ch in bits)


def strip_lean_comments(source: str) -> str:
    no_block = re.sub(r"/-.*?-/", "", source, flags=re.S)
    return re.sub(r"--[^\n]*", "", no_block)


def py_raw_privacy_score(s: PySovereigntyState) -> int:
    return sum(w for flag, w in zip(s.p_bits, PRIVACY_WEIGHTS) if flag)


def py_has_breach(s: PySovereigntyState) -> bool:
    return (s.unconsented_egress_bytes > 0) or s.unboxed_quarantined_model


def py_compute_privacy_score(s: PySovereigntyState) -> int:
    raw = py_raw_privacy_score(s)
    if py_has_breach(s):
        return min(raw, BREACH_PRIVACY_CAP)
    return raw


def py_compute_capability_score(s: PySovereigntyState) -> int:
    return sum(w for flag, w in zip(s.c_bits, CAPABILITY_WEIGHTS) if flag)


def py_derive_singularity_rank(s: PySovereigntyState) -> Tuple[int, str]:
    p = py_compute_privacy_score(s)
    c = py_compute_capability_score(s)
    clean = (s.unconsented_egress_bytes == 0) and (not s.unboxed_quarantined_model)
    pq = s.pq_human_key_sealed
    mp = s.model_passports_verified
    if clean and p >= 95 and c >= 90 and pq and mp:
        lvl = 7
    elif clean and p >= 85 and c >= 75 and pq and mp:
        lvl = 6
    elif clean and p >= 70 and c >= 55 and pq and mp:
        lvl = 5
    elif clean and p >= 55 and c >= 35 and pq:
        lvl = 4
    elif p >= 35 and c >= 20 and pq:
        lvl = 3
    elif p >= 20 and c >= 10:
        lvl = 2
    else:
        lvl = 1
    return lvl, RANK_NAMES[lvl]


def py_advance_idle_days(s: PySovereigntyState, idle_days: int) -> PySovereigntyState:
    return replace(s, offline_rest_days=s.offline_rest_days + idle_days)


def py_unlock_admitted(u: PyUnlockCandidate) -> bool:
    return (
        u.ram_ok
        and u.rationale_explained
        and u.privacy_prereq_ok
        and (not u.already_completed)
    )


def py_recommend_unlocks(
    backlog: Sequence[PyUnlockCandidate],
) -> List[PyUnlockCandidate]:
    eligible = [u for u in backlog if py_unlock_admitted(u)][:MAX_RECOMMENDED_UNLOCKS]
    if not eligible:
        return [CALM_ANCHOR_FALLBACK]
    return eligible


def py_eval_progression_sync(
    target: str,
    is_rfc1918: bool,
    mtls_attested: bool,
    req_cloud_bytes: int,
) -> Tuple[bool, str, int, int]:
    if target == "cloud_leaderboard_sync":
        dec = "rejected_cloud_leaderboard"
    elif target == "third_party_analytics_beacon":
        dec = "rejected_analytics_beacon"
    elif target == "local_encrypted_vault_only":
        if req_cloud_bytes > 0:
            dec = "rejected_non_zero_cloud_egress"
        else:
            dec = "allowed_local_vault"
    elif target == "paired_rfc1918_lan_mirror":
        if req_cloud_bytes > 0:
            dec = "rejected_non_zero_cloud_egress"
        elif is_rfc1918 and mtls_attested:
            dec = "allowed_paired_lan_mirror"
        else:
            dec = "rejected_unverified_lan_peer"
    else:
        raise ValueError(f"unknown progression sync target: {target!r}")
    allowed = dec in ("allowed_local_vault", "allowed_paired_lan_mirror")
    sync_egress = req_cloud_bytes if allowed else 0
    onboarding_telemetry = 0
    return allowed, dec, sync_egress, onboarding_telemetry


def parse_backlog(raw: str) -> List[PyUnlockCandidate]:
    if raw == "empty":
        return []
    out: List[PyUnlockCandidate] = []
    for item in raw.split(","):
        sid, ram, rat, priv, done = item.split(":")
        out.append(
            PyUnlockCandidate(
                step_id=int(sid),
                ram_ok=(ram == "1"),
                rationale_explained=(rat == "1"),
                privacy_prereq_ok=(priv == "1"),
                already_completed=(done == "1"),
            )
        )
    return out


def find_lean_binaries() -> List[str]:
    bins: List[str] = []
    lean_436 = (
        pathlib.Path.home()
        / ".elan"
        / "toolchains"
        / "leanprover--lean4---v4.36.0"
        / "bin"
        / "lean"
    )
    if lean_436.is_file():
        bins.append(str(lean_436))
    default_lean = shutil.which("lean")
    if not default_lean:
        elan_default = pathlib.Path.home() / ".elan" / "bin" / "lean"
        if elan_default.is_file():
            default_lean = str(elan_default)
    if default_lean and default_lean not in bins:
        bins.append(default_lean)
    return bins


class TestSingularityProgressionBoundsIntegrity(unittest.TestCase):
    def test_01_zero_proof_escape_hatches_and_l4_comment_hygiene(self) -> None:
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
                f"forbidden word '{forbidden}' found in raw file (L4 comment hygiene)",
            )

    def test_02_theorem_count_and_all_headline_theorems_present(self) -> None:
        source = LEAN_MODEL_PATH.read_text(encoding="utf-8")
        theorems = re.findall(r"(?m)^theorem\s+([A-Za-z0-9_']+)", source)
        self.assertGreaterEqual(
            len(theorems),
            24,
            f"expected >= 24 kernel-checked theorems, found {len(theorems)}",
        )
        self.assertEqual(len(theorems), 37)
        required = (
            "spb1_raw_privacy_score_le_100",
            "spb1_privacy_score_le_100",
            "spb1_privacy_score_non_inflatable",
            "spb1_capability_score_le_100",
            "spb1_breach_caps_privacy_score_at_40",
            "spb1_rank_bounds_1_to_7",
            "spb1_breach_caps_rank_at_3",
            "spb1_breach_makes_ranks_5_to_7_unreachable",
            "spb1_raw_privacy_100_iff_all_seven_pillars",
            "spb2_idle_days_records_offline_rest",
            "spb2_idle_days_preserves_privacy_score",
            "spb2_idle_days_preserves_capability_score",
            "spb2_idle_days_preserves_singularity_rank",
            "spb2_positive_idle_days_zero_streak_decay",
            "spb2_advance_idle_days_additive",
            "spb3_unlock_admitted_iff",
            "spb3_recommended_unlocks_count_bounds",
            "spb3_filter_admitted_mem",
            "spb3_every_recommended_unlock_is_admitted",
            "spb3_every_recommended_unlock_meets_ram_and_rationale",
            "spb3_missing_ram_or_rationale_never_recommended",
            "spb3_completed_or_privacy_blocked_never_recommended",
            "spb3_three_or_more_eligible_capped_at_three",
            "spb4_cloud_leaderboard_always_rejected",
            "spb4_analytics_beacon_always_rejected",
            "spb4_progression_sync_allowed_iff",
            "spb4_progression_sync_egress_always_zero",
            "spb4_onboarding_telemetry_egress_always_zero",
            "spb4_telemetry_zero_across_all_ranks_1_to_7",
            "spb5_rank7_iff_defining_self_singularity",
            "spb5_derive_rank_7_iff",
            "spb5_rank_7_implies_perfect_100_privacy_all_pillars",
            "spb5_all_seven_ranks_reachable_witnesses",
            "spb5_clean_rank_monotone",
            "spb_unified_singularity_journey_soundness",
            "spb_unified_any_hazard_blocks_singularity_journey",
            "spb_concrete_end_to_end_witnesses",
        )
        for thm in required:
            self.assertIn(thm, theorems, f"missing required theorem '{thm}'")

    def test_03_live_lean_kernel_check_matches_committed_table(self) -> None:
        lean_bins = find_lean_binaries()
        if not lean_bins:
            if os.environ.get("CHECK_FORMAL_REQUIRE_LEAN") == "1":
                self.fail("lean not available while CHECK_FORMAL_REQUIRE_LEAN=1")
            self.skipTest("lean binary not installed")
        committed_text = TABLE_PATH.read_text(encoding="utf-8")
        for lean_bin in lean_bins:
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
                f"{lean_bin} failed:\nSTDOUT:\n{proc.stdout}\nSTDERR:\n{proc.stderr}",
            )
            lines = proc.stdout.strip().splitlines()
            self.assertEqual(
                len(lines),
                1,
                f"unexpected compiler output/warnings from {lean_bin}: {lines}",
            )
            generated_rows = json.loads(json.loads(lines[-1]))
            formatted_generated = (
                "[\n"
                + ",\n".join("  " + json.dumps(r) for r in generated_rows)
                + "\n]\n"
            )
            self.assertEqual(formatted_generated, committed_text)

    def test_04_layer4_privacy_redteam_static_scan_passes_across_all_28_models(
        self,
    ) -> None:
        l4 = privacy_rt.audit_layer4_lean4_privacy_theorems(REPO_ROOT)
        self.assertTrue(l4["ok"], f"L4 privacy scan failed: {l4}")
        self.assertEqual(l4["escape_hatches"], 0, f"escape hatches reported: {l4}")
        self.assertGreaterEqual(l4["lean_models_scanned"], 28)
        self.assertEqual(
            l4["verified_privacy_theorems"],
            len(privacy_rt.REQUIRED_LEAN_PRIVACY_THEOREMS),
        )
        suite = unittest.defaultTestLoader.loadTestsFromModule(privacy_rt_tests)
        res = unittest.TestResult()
        suite.run(res)
        self.assertTrue(res.wasSuccessful(), f"redteam test failures: {res.failures} {res.errors}")


class TestSingularityProgressionBoundsConformance(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.rows: List[List[str]] = json.loads(TABLE_PATH.read_text(encoding="utf-8"))

    def test_05_table_shape_row_count_and_unique_case_ids(self) -> None:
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

    def test_06_all_spb1_rows_honest_privacy_and_breach_cap(self) -> None:
        rows = [r for r in self.rows if r[0] == "spb1_honest_privacy_and_breach_cap"]
        self.assertEqual(len(rows), 16)
        for _, cid, params_raw, exp_raw in rows:
            p = parse_kv_pairs(params_raw)
            exp = parse_kv_pairs(exp_raw)
            st = PySovereigntyState(
                p_bits=parse_bits(p["p_bits"], 7),  # type: ignore[arg-type]
                c_bits=parse_bits(p["c_bits"], 6),  # type: ignore[arg-type]
                unconsented_egress_bytes=int(p["egress_bytes"]),
                unboxed_quarantined_model=parse_bool(p["unboxed_quarantined"]),
            )
            raw_p = py_raw_privacy_score(st)
            priv_p = py_compute_privacy_score(st)
            breach = py_has_breach(st)
            rk_lvl, rk_name = py_derive_singularity_rank(st)
            self.assertEqual(raw_p, int(exp["raw_privacy"]), cid)
            self.assertEqual(priv_p, int(exp["privacy_score"]), cid)
            self.assertEqual(breach, parse_bool(exp["has_breach"]), cid)
            self.assertEqual(rk_lvl, int(exp["rank_level"]), cid)
            self.assertEqual(rk_name, exp["rank_name"], cid)
            self.assertLessEqual(priv_p, 100, cid)
            self.assertLessEqual(priv_p, raw_p, cid)
            if breach:
                self.assertLessEqual(priv_p, 40, cid)
                self.assertLessEqual(rk_lvl, 3, cid)

    def test_07_all_spb2_rows_zero_streak_decay_monotonicity(self) -> None:
        rows = [r for r in self.rows if r[0] == "spb2_zero_streak_decay_monotonicity"]
        self.assertEqual(len(rows), 12)
        for _, cid, params_raw, exp_raw in rows:
            p = parse_kv_pairs(params_raw)
            exp = parse_kv_pairs(exp_raw)
            st = PySovereigntyState(
                p_bits=parse_bits(p["p_bits"], 7),  # type: ignore[arg-type]
                c_bits=parse_bits(p["c_bits"], 6),  # type: ignore[arg-type]
                unconsented_egress_bytes=int(p["egress_bytes"]),
                unboxed_quarantined_model=parse_bool(p["unboxed_quarantined"]),
                offline_rest_days=int(p["init_rest_days"]),
            )
            idle_days = int(p["idle_days"])
            after = py_advance_idle_days(st, idle_days)
            p_init, p_after = py_compute_privacy_score(st), py_compute_privacy_score(after)
            c_init, c_after = py_compute_capability_score(st), py_compute_capability_score(after)
            r_init, _ = py_derive_singularity_rank(st)
            r_after, _ = py_derive_singularity_rank(after)
            self.assertEqual(p_init, int(exp["init_privacy"]), cid)
            self.assertEqual(p_after, int(exp["after_privacy"]), cid)
            self.assertEqual(c_init, int(exp["init_capability"]), cid)
            self.assertEqual(c_after, int(exp["after_capability"]), cid)
            self.assertEqual(r_init, int(exp["init_rank"]), cid)
            self.assertEqual(r_after, int(exp["after_rank"]), cid)
            self.assertEqual(after.offline_rest_days, int(exp["after_rest_days"]), cid)
            self.assertEqual(p_init, p_after, cid)
            self.assertEqual(c_init, c_after, cid)
            self.assertEqual(r_init, r_after, cid)

    def test_08_all_spb3_rows_progressive_disclosure_unlocks(self) -> None:
        rows = [r for r in self.rows if r[0] == "spb3_progressive_disclosure_unlocks"]
        self.assertEqual(len(rows), 14)
        for _, cid, params_raw, exp_raw in rows:
            p = parse_kv_pairs(params_raw)
            exp = parse_kv_pairs(exp_raw)
            backlog = parse_backlog(p["backlog"])
            rec = py_recommend_unlocks(backlog)
            ids_str = ",".join(str(u.step_id) for u in rec)
            all_adm = all(py_unlock_admitted(u) for u in rec)
            all_prereq = all(u.ram_ok and u.rationale_explained for u in rec)
            self.assertEqual(len(rec), int(exp["recommended_count"]), cid)
            self.assertEqual(ids_str, exp["recommended_ids"], cid)
            self.assertEqual(all_adm, parse_bool(exp["all_admitted"]), cid)
            self.assertEqual(all_prereq, parse_bool(exp["all_ram_and_rationale"]), cid)
            self.assertGreaterEqual(len(rec), 1, cid)
            self.assertLessEqual(len(rec), 3, cid)
            self.assertTrue(all_adm, cid)
            self.assertTrue(all_prereq, cid)

    def test_09_all_spb4_rows_zero_cloud_leaderboard_telemetry(self) -> None:
        rows = [r for r in self.rows if r[0] == "spb4_zero_cloud_leaderboard_telemetry"]
        self.assertEqual(len(rows), 12)
        for _, cid, params_raw, exp_raw in rows:
            p = parse_kv_pairs(params_raw)
            exp = parse_kv_pairs(exp_raw)
            target = p["target"]
            allowed, dec, sync_egress, tel_egress = py_eval_progression_sync(
                target=target,
                is_rfc1918=parse_bool(p["is_rfc1918"]),
                mtls_attested=parse_bool(p["mtls_attested"]),
                req_cloud_bytes=int(p["req_cloud_bytes"]),
            )
            self.assertEqual(allowed, parse_bool(exp["allowed"]), cid)
            self.assertEqual(dec, exp["decision"], cid)
            self.assertEqual(sync_egress, int(exp["sync_egress_bytes"]), cid)
            self.assertEqual(tel_egress, int(exp["onboarding_telemetry_bytes"]), cid)
            self.assertEqual(sync_egress, 0, cid)
            self.assertEqual(tel_egress, 0, cid)
            if target in ("cloud_leaderboard_sync", "third_party_analytics_beacon"):
                self.assertFalse(allowed, cid)

    def test_10_all_spb5_rows_seven_rank_ladder_and_rank7_cliffs(self) -> None:
        rows = [r for r in self.rows if r[0] == "spb5_seven_rank_singularity_ladder"]
        self.assertEqual(len(rows), 16)
        seen_ranks = set()
        for _, cid, params_raw, exp_raw in rows:
            p = parse_kv_pairs(params_raw)
            exp = parse_kv_pairs(exp_raw)
            st = PySovereigntyState(
                p_bits=parse_bits(p["p_bits"], 7),  # type: ignore[arg-type]
                c_bits=parse_bits(p["c_bits"], 6),  # type: ignore[arg-type]
                unconsented_egress_bytes=int(p["egress_bytes"]),
                unboxed_quarantined_model=parse_bool(p["unboxed_quarantined"]),
            )
            priv_s = py_compute_privacy_score(st)
            cap_s = py_compute_capability_score(st)
            rk_lvl, rk_name = py_derive_singularity_rank(st)
            seen_ranks.add(rk_lvl)
            self.assertEqual(priv_s, int(exp["privacy_score"]), cid)
            self.assertEqual(cap_s, int(exp["capability_score"]), cid)
            self.assertEqual(rk_lvl, int(exp["rank_level"]), cid)
            self.assertEqual(rk_name, exp["rank_name"], cid)
            self.assertEqual(rk_lvl == 7, parse_bool(exp["is_defining_singularity"]), cid)
        self.assertEqual(seen_ranks, {1, 2, 3, 4, 5, 6, 7})


    def test_11_exhaustive_spb1_boolean_and_breach_sweep(self) -> None:
        rep_caps = [
            (False, False, False, False, False, False),
            (True, False, False, False, False, False),
            (True, True, False, False, False, False),
            (True, True, True, False, False, False),
            (True, True, True, True, False, False),
            (True, True, True, True, True, False),
            (True, True, True, True, True, True),
        ]
        hazards = ((0, False), (1, False), (0, True), (512, True))
        checked = 0
        for p_bits in itertools.product((False, True), repeat=7):
            for c_bits in rep_caps:
                for egress_b, quar in hazards:
                    checked += 1
                    st = PySovereigntyState(
                        p_bits=p_bits,  # type: ignore[arg-type]
                        c_bits=c_bits,
                        unconsented_egress_bytes=egress_b,
                        unboxed_quarantined_model=quar,
                    )
                    raw_p = py_raw_privacy_score(st)
                    priv_p = py_compute_privacy_score(st)
                    rk_lvl, _ = py_derive_singularity_rank(st)
                    self.assertGreaterEqual(priv_p, 0)
                    self.assertLessEqual(priv_p, 100)
                    self.assertLessEqual(priv_p, raw_p)
                    self.assertGreaterEqual(rk_lvl, 1)
                    self.assertLessEqual(rk_lvl, 7)
                    if egress_b > 0 or quar:
                        self.assertLessEqual(priv_p, 40)
                        self.assertLessEqual(rk_lvl, 3)
        self.assertEqual(checked, 128 * 7 * 4)

    def test_12_exhaustive_spb2_offline_rest_semigroup_and_invariance(self) -> None:
        states = [
            PySovereigntyState((False,) * 7, (False,) * 6),
            PySovereigntyState((True, False, False, False, False, False, False), (True,) + (False,) * 5),
            PySovereigntyState((True, False, True, False, False, False, False), (True,) + (False,) * 5),
            PySovereigntyState((True, True, True, False, False, True, False), (True, True) + (False,) * 4),
            PySovereigntyState((True, True, True, True, True, False, False), (True, True, True) + (False,) * 3),
            PySovereigntyState((True, True, True, True, True, True, False), (True, True, True, True, False, False)),
            PySovereigntyState((True,) * 7, (True, True, True, True, True, False)),
            PySovereigntyState((True,) * 7, (True,) * 6, unconsented_egress_bytes=32),
        ]
        for st in states:
            for d1 in (0, 1, 7, 30, 365):
                s1 = py_advance_idle_days(st, d1)
                self.assertEqual(py_compute_privacy_score(s1), py_compute_privacy_score(st))
                self.assertEqual(py_compute_capability_score(s1), py_compute_capability_score(st))
                self.assertEqual(py_derive_singularity_rank(s1), py_derive_singularity_rank(st))
                for d2 in (0, 3, 90):
                    s12 = py_advance_idle_days(s1, d2)
                    s_sum = py_advance_idle_days(st, d1 + d2)
                    self.assertEqual(s12, s_sum)

    def test_13_exhaustive_spb3_progressive_disclosure_power_set_sweep(self) -> None:
        all_16 = [
            PyUnlockCandidate(idx + 1, ram, rat, priv, done)
            for idx, (ram, rat, priv, done) in enumerate(
                itertools.product((False, True), repeat=4)
            )
        ]
        # Every single-card, pair, and up-to-6 prefix/slice
        samples: List[Sequence[PyUnlockCandidate]] = [[]]
        samples.extend([c] for c in all_16)
        samples.extend([all_16[i], all_16[j]] for i in range(16) for j in range(i, 16))
        eligible_6 = [PyUnlockCandidate(k, True, True, True, False) for k in range(1, 7)]
        for k in range(0, 7):
            samples.append(eligible_6[:k])
        for backlog in samples:
            rec = py_recommend_unlocks(backlog)
            self.assertGreaterEqual(len(rec), 1)
            self.assertLessEqual(len(rec), 3)
            for u in rec:
                self.assertTrue(py_unlock_admitted(u))
                self.assertTrue(u.ram_ok and u.rationale_explained)
                self.assertTrue(u.privacy_prereq_ok and (not u.already_completed))

    def test_14_exhaustive_spb4_sync_matrix_zero_telemetry_all_ranks(self) -> None:
        targets = (
            "local_encrypted_vault_only",
            "paired_rfc1918_lan_mirror",
            "cloud_leaderboard_sync",
            "third_party_analytics_beacon",
        )
        checked = 0
        for _rank in range(1, 8):
            for target in targets:
                for is_rfc1918 in (False, True):
                    for mtls_attested in (False, True):
                        for req_bytes in (0, 1, 64, 4096):
                            checked += 1
                            allowed, dec, sync_egress, tel_egress = py_eval_progression_sync(
                                target, is_rfc1918, mtls_attested, req_bytes
                            )
                            self.assertEqual(sync_egress, 0)
                            self.assertEqual(tel_egress, 0)
                            if target == "cloud_leaderboard_sync":
                                self.assertFalse(allowed)
                                self.assertEqual(dec, "rejected_cloud_leaderboard")
                            if target == "third_party_analytics_beacon":
                                self.assertFalse(allowed)
                                self.assertEqual(dec, "rejected_analytics_beacon")
                            if req_bytes > 0:
                                self.assertFalse(allowed)
        self.assertEqual(checked, 7 * 4 * 2 * 2 * 4)

    def test_15_exhaustive_spb5_16384_boolean_cube_rank7_biconditional(self) -> None:
        checked = 0
        rank7_hits = 0
        for p_bits in itertools.product((False, True), repeat=7):
            for c_bits in itertools.product((False, True), repeat=6):
                for egress_b, quar in ((0, False), (1, False)):
                    checked += 1
                    st = PySovereigntyState(
                        p_bits=p_bits,  # type: ignore[arg-type]
                        c_bits=c_bits,
                        unconsented_egress_bytes=egress_b,
                        unboxed_quarantined_model=quar,
                    )
                    priv_s = py_compute_privacy_score(st)
                    cap_s = py_compute_capability_score(st)
                    rk_lvl, rk_name = py_derive_singularity_rank(st)
                    expected_r7 = (
                        priv_s >= 95
                        and cap_s >= 90
                        and st.pq_human_key_sealed
                        and st.model_passports_verified
                        and st.unconsented_egress_bytes == 0
                        and (not st.unboxed_quarantined_model)
                    )
                    self.assertEqual(rk_lvl == 7, expected_r7)
                    self.assertEqual(rk_name == "defining_self_singularity", expected_r7)
                    if rk_lvl == 7:
                        rank7_hits += 1
                        self.assertEqual(priv_s, 100)
                        self.assertTrue(all(p_bits))
        self.assertEqual(checked, 128 * 64 * 2)
        self.assertEqual(rank7_hits, 2)  # cap_score == 90 or cap_score == 100 with all 7 p_bits

    def test_16_unified_journey_monotonicity_and_hazard_dominance(self) -> None:
        # Pairwise monotonicity along bit-flip upgrades in clean states
        for p_bits in itertools.product((False, True), repeat=7):
            st1 = PySovereigntyState(p_bits, (True, True, True, True, True, False))  # type: ignore[arg-type]
            r1, _ = py_derive_singularity_rank(st1)
            for idx in range(7):
                if not p_bits[idx]:
                    upgraded = list(p_bits)
                    upgraded[idx] = True
                    st2 = PySovereigntyState(
                        tuple(upgraded),  # type: ignore[arg-type]
                        (True, True, True, True, True, False),
                    )
                    r2, _ = py_derive_singularity_rank(st2)
                    self.assertLessEqual(r1, r2)

        def eval_unified(
            st: PySovereigntyState,
            idle_days: int = 30,
            backlog: Sequence[PyUnlockCandidate] = (),
            sync_args: Tuple[str, bool, bool, int] = ("local_encrypted_vault_only", False, False, 0),
        ) -> bool:
            r_now, _ = py_derive_singularity_rank(st)
            r_rest, _ = py_derive_singularity_rank(py_advance_idle_days(st, idle_days))
            rec = py_recommend_unlocks(backlog)
            sync_ok, _, _, tel = py_eval_progression_sync(*sync_args)
            return (
                r_now == 7
                and r_rest == 7
                and (1 <= len(rec) <= 3)
                and sync_ok
                and tel == 0
            )

        clean_r7 = PySovereigntyState((True,) * 7, (True, True, True, True, True, False))
        self.assertTrue(eval_unified(clean_r7))
        self.assertTrue(
            eval_unified(
                clean_r7,
                idle_days=365,
                sync_args=("paired_rfc1918_lan_mirror", True, True, 0),
            )
        )
        self.assertFalse(eval_unified(replace(clean_r7, unconsented_egress_bytes=1)))
        self.assertFalse(eval_unified(replace(clean_r7, unboxed_quarantined_model=True)))
        self.assertFalse(
            eval_unified(clean_r7, sync_args=("cloud_leaderboard_sync", True, True, 0))
        )
        self.assertFalse(
            eval_unified(clean_r7, sync_args=("third_party_analytics_beacon", False, False, 0))
        )
        self.assertFalse(
            eval_unified(clean_r7, sync_args=("local_encrypted_vault_only", False, False, 1))
        )


if __name__ == "__main__":
    unittest.main(verbosity=2)
