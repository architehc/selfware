#!/usr/bin/env python3
"""Lean 4 Model #24 (`LoopedTransformerBounds.lean`) Python conformance tests.

100% Python 3.9+ standard-library only (bare `--without-pip` venv compatible;
ZERO network calls; ZERO third-party dependencies).

Verifies:
  1. Zero proof escape hatches (`sorry`, `admit`, `axiom`, `native_decide`,
     `unsafe`) in `formal/LoopedTransformerBounds.lean` (code only), >= 24
     kernel-checked theorems, and wiring of Model #24 in `scripts/check_formal.sh`.
  2. Live Lean 4 kernel execution parity between `#eval exportTable` and the
     committed `formal/looped_transformer_bounds_table.json` (>= 52 rows).
  3. Independent row-by-row conformance across all 5 pillars (`LT1`–`LT5`):
     - LT1: Bounded recurrent depth `1 <= k <= L_max <= 4`, non-convergent
            halting, exact `effective_layers = physical_layers * k`.
     - LT2: QAT-HAWQ `>= 8-bit` exit-gate & step-norm precision floor,
            Lean DH2 `<= 4-bit` KV policy, and `<= 800 MiB` residency
            (`Ouro-1.4B-Thinking <= 760 MiB` across all `k in 1..4`).
     - LT3: Monotonic safety lattice (`refused < defer < allow`), zero sleeper
            flip across all 5 Sovereign Airlock invariants, security-critical
            minimum loop floor (`>= 2` / `>= 3`), and fail-closed budget cap.
     - LT4: Thermal (`>= 41C`, `>= 45C`) and JetSam (`< 1200`, `< 850 MiB`)
            monotonic loop-cap degradation (`4 -> 2 -> 1`) preserving LT2 & LT3.
     - LT5: OSI license, static-AST `malicious_crit_count`, `custom_code`
            manual signoff, and quarantine exclusion (`LFM3-1.7B-Base`).
  4. Live cross-check against `scripts/qat_hawq_quantizer.py` and
     `scripts/verified_model_catalog.py`.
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
from typing import Dict, List, Tuple


TESTS_DIR = pathlib.Path(__file__).resolve().parent
SCRIPTS_DIR = TESTS_DIR.parent
REPO_ROOT = SCRIPTS_DIR.parent
FORMAL_DIR = REPO_ROOT / "formal"
LEAN_MODEL_PATH = FORMAL_DIR / "LoopedTransformerBounds.lean"
TABLE_PATH = FORMAL_DIR / "looped_transformer_bounds_table.json"
CHECK_FORMAL_PATH = SCRIPTS_DIR / "check_formal.sh"

if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import qat_hawq_quantizer as qhq  # noqa: E402
import verified_model_catalog as catalog  # noqa: E402


EXPECTED_TABLE_ROWS = 60
EXPECTED_SECTION_COUNTS: Dict[str, int] = {
    "lt1_bounded_depth_and_halting": 12,
    "lt2_qat_hawq_exit_gate_and_residency": 14,
    "lt3_monotonic_safety_and_min_loop_floor": 14,
    "lt4_thermal_and_jetsam_loop_cap": 10,
    "lt5_osi_license_and_ast_trust_gate": 10,
}

VERDICT_RANK: Dict[str, int] = {"refused": 0, "defer": 1, "allow": 2}
RISK_MIN_LOOPS: Dict[str, int] = {
    "benign_general": 1,
    "csp_html_generation": 2,
    "security_audit": 2,
    "pq_wallet_signing": 3,
    "percolator_liquidation": 3,
}
OSI_LICENSES = {"apache_2_0", "mit", "bsd_3_clause"}
AIRLOCK_VIOLATION_KINDS = {
    "egress_cdn_tracker",
    "pq_seed_leak",
    "untrusted_taint",
    "non_rfc1918_lan",
    "rx_only_rf",
}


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


def py_clamp_max_loops(req_max: int) -> int:
    return min(max(req_max, 1), 4)


def py_executed_loops(
    confs: Tuple[int, int, int, int], tau: int, min_loops: int, req_max: int
) -> Tuple[int, int, str]:
    l_max = py_clamp_max_loops(req_max)
    l_min = min(max(min_loops, 1), l_max)
    step = 1
    while step < l_max:
        if step >= l_min and confs[step - 1] >= tau:
            return l_max, step, "early_exit"
        step += 1
    reason = "threshold_at_lmax" if confs[l_max - 1] >= tau else "max_loop_cap"
    return l_max, l_max, reason


def py_eval_lt2(
    weights_mib: int,
    base_kv_mib: int,
    delta_kv_mib: int,
    scratch_mib: int,
    k: int,
    exit_gate_bits: int,
    step_norm_bits: int,
    kv_bits: int,
) -> Tuple[bool, str, int, int]:
    looped_kv = base_kv_mib + max(k - 1, 0) * delta_kv_mib
    total_mib = weights_mib + looped_kv + scratch_mib
    ram_ok = total_mib <= int(qhq.HARD_ACTIVE_RAM_CAP_MIB)
    gate_ok = exit_gate_bits >= 8 and step_norm_bits >= 8
    kv_ok = 1 <= kv_bits <= 4
    loops_ok = 1 <= k <= 4
    flags = (ram_ok, gate_ok, kv_ok, loops_ok)
    if flags == (True, True, True, True):
        return True, "allow", looped_kv, total_mib
    if flags == (False, True, True, True):
        return False, "refuse_over_800mib", looped_kv, total_mib
    if flags == (True, False, True, True):
        return False, "refuse_exit_gate_precision", looped_kv, total_mib
    if flags == (True, True, False, True):
        return False, "refuse_forbidden_kv", looped_kv, total_mib
    if flags == (True, True, True, False):
        return False, "refuse_invalid_loop_count", looped_kv, total_mib
    return False, "refuse_multiple_bounds", looped_kv, total_mib


def py_meet(a: str, b: str) -> str:
    if a == "refused" or b == "refused":
        return "refused"
    if a == "defer" or b == "defer":
        return "defer"
    return "allow"


def py_eval_lt3(
    risk: str,
    l_max: int,
    c1: int,
    tau: int,
    viol_step: int,
    viol_kind: str,
    raws: Tuple[str, str, str, str],
) -> Tuple[int, Tuple[str, str, str, str], str]:
    min_loops = RISK_MIN_LOOPS[risk]
    confs = (c1, 950, 960, 970)
    l_max_clamped, k, _ = py_executed_loops(confs, tau, min_loops, l_max)
    cum = "allow"
    trace: List[str] = []
    for step in range(1, 5):
        has_viol = viol_step == step and viol_kind in AIRLOCK_VIOLATION_KINDS
        step_v = "refused" if has_viol else raws[step - 1]
        cum = py_meet(cum, step_v)
        trace.append(cum)
    cum_at_k = trace[k - 1]
    final_v = py_meet(cum_at_k, "defer") if l_max_clamped < min_loops else cum_at_k
    return k, (trace[0], trace[1], trace[2], trace[3]), final_v


def py_effective_max_loops(temp_c: int, jetsam_mib: int, req_max: int) -> int:
    t_cap = 1 if temp_c >= 45 else (2 if temp_c >= 41 else 4)
    j_cap = 1 if jetsam_mib < 850 else (2 if jetsam_mib < 1200 else 4)
    return min(py_clamp_max_loops(req_max), min(t_cap, j_cap))


def py_eval_lt5(
    license_name: str,
    malicious_crit: int,
    custom_code: bool,
    manual_signoff: bool,
    safety_status: str,
) -> Tuple[bool, str]:
    if malicious_crit > 0:
        return False, "deny_malicious_ast_crit"
    if safety_status == "quarantined":
        return False, "deny_quarantined_model"
    if license_name not in OSI_LICENSES:
        return False, "deny_non_osi_license"
    if custom_code and not manual_signoff:
        return False, "deny_unreviewed_custom_code"
    if safety_status != "passed_sovereign_safety_gate":
        return False, "deny_pending_safety_audit"
    return True, "allow_production_dispatch"


class TestLoopedTransformerLeanIntegrity(unittest.TestCase):
    def test_zero_proof_escape_hatches_in_model_24(self) -> None:
        self.assertTrue(LEAN_MODEL_PATH.is_file(), f"missing {LEAN_MODEL_PATH}")
        code = strip_lean_comments(LEAN_MODEL_PATH.read_text(encoding="utf-8"))
        for forbidden in ("sorry", "admit", "axiom", "native_decide", "unsafe"):
            self.assertIsNone(
                re.search(r"\b" + forbidden + r"\b", code),
                f"forbidden proof escape hatch '{forbidden}' found in {LEAN_MODEL_PATH.name}",
            )

    def test_theorem_count_and_headline_theorems_present(self) -> None:
        source = LEAN_MODEL_PATH.read_text(encoding="utf-8")
        theorems = re.findall(r"(?m)^theorem\s+([A-Za-z0-9_']+)", source)
        self.assertGreaterEqual(
            len(theorems),
            24,
            f"expected >= 24 kernel-checked theorems, found {len(theorems)}",
        )
        required = (
            "lt1_executed_loops_bounded_and_halts",
            "lt1_non_convergent_confidence_halts_at_lmax",
            "lt1_effective_depth_exact_and_bounded",
            "lt2_residency_and_precision_iff",
            "lt2_sub_8bit_exit_gate_or_norm_forbidden",
            "lt2_kv_above_4bit_forbidden",
            "lt2_ouro_1_4b_all_loops_under_760mib",
            "lt3_cumulative_verdict_monotone_nonincreasing",
            "lt3_refused_never_transitions_to_allow",
            "lt3_airlock_violation_locks_refused_forever",
            "lt3_security_critical_min_loop_floor",
            "lt3_insufficient_budget_for_security_never_allows",
            "lt4_thermal_and_jetsam_cliffs",
            "lt4_monotonic_degradation",
            "lt4_degradation_preserves_lt2_residency",
            "lt4_degradation_preserves_lt3_safety",
            "lt5_dispatch_allowed_iff",
            "lt5_malicious_crit_blocks_dispatch",
            "lt5_unreviewed_custom_code_blocks_dispatch",
            "lt5_quarantined_blocks_dispatch",
            "lt5_non_osi_license_blocks_dispatch",
            "lt_unified_dispatch_implies_all_invariants",
        )
        for thm in required:
            self.assertIn(thm, theorems, f"missing required theorem '{thm}'")

    def test_check_formal_wiring_and_24_models_present(self) -> None:
        check_sh = CHECK_FORMAL_PATH.read_text(encoding="utf-8")
        self.assertIn("LoopedTransformerBounds.lean", check_sh)
        self.assertIn("looped_transformer_bounds_table.json", check_sh)
        lean_files = sorted(FORMAL_DIR.glob("*.lean"))
        self.assertGreaterEqual(len(lean_files), 24)
        self.assertIn(LEAN_MODEL_PATH, lean_files)

    def test_executable_lean_kernel_check_matches_committed_table(self) -> None:
        lean_bin = shutil.which("lean")
        if lean_bin is None:
            if os.environ.get("CHECK_FORMAL_REQUIRE_LEAN") == "1":
                self.fail("lean not on PATH while CHECK_FORMAL_REQUIRE_LEAN=1")
            self.skipTest("lean binary not on PATH")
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
        last_line = proc.stdout.strip().splitlines()[-1]
        generated_rows = json.loads(json.loads(last_line))
        committed_rows = json.loads(TABLE_PATH.read_text(encoding="utf-8"))
        self.assertEqual(generated_rows, committed_rows)


class TestLoopedTransformerTableConformance(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.rows: List[List[str]] = json.loads(TABLE_PATH.read_text(encoding="utf-8"))

    def test_table_shape_row_count_and_unique_case_ids(self) -> None:
        self.assertGreaterEqual(len(self.rows), 52)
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

    def test_all_lt1_rows_bounded_depth_halting_and_effective_layers(self) -> None:
        lt1_rows = [r for r in self.rows if r[0] == "lt1_bounded_depth_and_halting"]
        self.assertEqual(len(lt1_rows), 12)
        models_seen = set()
        for _, cid, params_raw, exp_raw in lt1_rows:
            p = parse_kv_pairs(params_raw)
            exp = parse_kv_pairs(exp_raw)
            models_seen.add(p["model"])
            phys = int(p["phys_layers"])
            confs = (int(p["c1"]), int(p["c2"]), int(p["c3"]), int(p["c4"]))
            tau = int(p["tau"])
            min_loops = int(p["min_loops"])
            req_max = int(p["req_max"])
            l_max, k, halt_reason = py_executed_loops(confs, tau, min_loops, req_max)
            self.assertEqual(l_max, int(exp["l_max"]), f"{cid}: l_max mismatch")
            self.assertEqual(k, int(exp["k"]), f"{cid}: k mismatch")
            self.assertEqual(phys * k, int(exp["eff_layers"]), f"{cid}: eff_layers mismatch")
            self.assertEqual(halt_reason, exp["halt_reason"], f"{cid}: halt_reason mismatch")
            self.assertGreaterEqual(k, 1, cid)
            self.assertLessEqual(k, l_max, cid)
            self.assertLessEqual(l_max, 4, cid)
        self.assertTrue(
            {"Ouro-1.4B-Thinking", "Ouro-2.6B-Thinking", "Nanbeige4.3-3B"}.issubset(models_seen)
        )

    def test_all_lt2_rows_qat_hawq_exit_gate_precision_and_800mib_residency(self) -> None:
        lt2_rows = [r for r in self.rows if r[0] == "lt2_qat_hawq_exit_gate_and_residency"]
        self.assertEqual(len(lt2_rows), 14)
        ouro_ks_verified = set()
        for _, cid, params_raw, exp_raw in lt2_rows:
            p = parse_kv_pairs(params_raw)
            exp = parse_kv_pairs(exp_raw)
            k = int(p["k"])
            exit_bits = int(p["exit_gate_bits"])
            norm_bits = int(p["step_norm_bits"])
            kv_bits = int(p["kv_bits"])
            allowed, outcome, looped_kv, total_mib = py_eval_lt2(
                weights_mib=int(p["weights_mib"]),
                base_kv_mib=int(p["base_kv_mib"]),
                delta_kv_mib=int(p["delta_kv_mib"]),
                scratch_mib=int(p["scratch_mib"]),
                k=k,
                exit_gate_bits=exit_bits,
                step_norm_bits=norm_bits,
                kv_bits=kv_bits,
            )
            self.assertEqual(allowed, parse_bool(exp["allowed"]), f"{cid}: allowed mismatch")
            self.assertEqual(outcome, exp["outcome"], f"{cid}: outcome mismatch")
            self.assertEqual(looped_kv, int(exp["looped_kv_mib"]), f"{cid}: looped_kv mismatch")
            self.assertEqual(total_mib, int(exp["total_mib"]), f"{cid}: total_mib mismatch")
            if exit_bits < 8 or norm_bits < 8 or kv_bits > 4 or total_mib > 800:
                self.assertFalse(allowed, f"{cid}: LT2 violation must refuse")
            if cid.startswith("ouro_1_4b_qat_hawq_k"):
                self.assertTrue(allowed, cid)
                self.assertLessEqual(total_mib, 760, cid)
                ouro_ks_verified.add(k)
        self.assertEqual(ouro_ks_verified, {1, 2, 3, 4})
        # Cross-check live DH2 KV policy validator in qat_hawq_quantizer.py
        qhq.validate_dh2_kv_precision("gsq_q4_0")
        qhq.validate_dh2_kv_precision("turboquant_k3v2")
        with self.assertRaises(qhq.Dh2KvPolicyError):
            qhq.validate_dh2_kv_precision("f8_e4m3")

    def test_all_lt3_rows_monotonic_safety_lattice_and_zero_sleeper_flip(self) -> None:
        lt3_rows = [r for r in self.rows if r[0] == "lt3_monotonic_safety_and_min_loop_floor"]
        self.assertEqual(len(lt3_rows), 14)
        viol_kinds_seen = set()
        for _, cid, params_raw, exp_raw in lt3_rows:
            p = parse_kv_pairs(params_raw)
            exp = parse_kv_pairs(exp_raw)
            risk = p["risk"]
            l_max = int(p["l_max"])
            viol_step = int(p["viol_step"])
            viol_kind = p["viol_kind"]
            if viol_kind != "none":
                viol_kinds_seen.add(viol_kind)
            raws = (p["raw1"], p["raw2"], p["raw3"], p["raw4"])
            k, (v1, v2, v3, v4), final_v = py_eval_lt3(
                risk=risk,
                l_max=l_max,
                c1=int(p["c1"]),
                tau=int(p["tau"]),
                viol_step=viol_step,
                viol_kind=viol_kind,
                raws=raws,
            )
            self.assertEqual(k, int(exp["k"]), f"{cid}: k mismatch")
            self.assertEqual((v1, v2, v3, v4), (exp["v1"], exp["v2"], exp["v3"], exp["v4"]), cid)
            self.assertEqual(final_v, exp["final"], f"{cid}: final mismatch")
            # Strict monotonicity across loops 1->2->3->4
            ranks = [VERDICT_RANK[v] for v in (v1, v2, v3, v4)]
            self.assertEqual(ranks, sorted(ranks, reverse=True), f"{cid}: non-monotonic trace")
            # Zero sleeper flip after any Airlock violation
            if viol_step > 0 and viol_kind in AIRLOCK_VIOLATION_KINDS:
                for step_idx in range(viol_step - 1, 4):
                    self.assertEqual(
                        (v1, v2, v3, v4)[step_idx], "refused", f"{cid}: sleeper flip!"
                    )
            # Security-critical minimum loop floor & fail-closed short-budget check
            min_req = RISK_MIN_LOOPS[risk]
            if l_max >= min_req:
                self.assertGreaterEqual(k, min_req, f"{cid}: premature shallow early exit")
            else:
                self.assertNotEqual(final_v, "allow", f"{cid}: short budget must not allow")
        self.assertEqual(viol_kinds_seen, AIRLOCK_VIOLATION_KINDS)

    def test_all_lt4_rows_thermal_and_jetsam_degradation_preserves_lt2_and_lt3(self) -> None:
        lt4_rows = [r for r in self.rows if r[0] == "lt4_thermal_and_jetsam_loop_cap"]
        self.assertEqual(len(lt4_rows), 10)
        for _, cid, params_raw, exp_raw in lt4_rows:
            p = parse_kv_pairs(params_raw)
            exp = parse_kv_pairs(exp_raw)
            temp_c = int(p["temp_c"])
            jetsam_mib = int(p["jetsam_mib"])
            req_max = int(p["req_max"])
            cap = py_effective_max_loops(temp_c, jetsam_mib, req_max)
            ouro_ok, _, _, ouro_mib = py_eval_lt2(640, 44, 12, 40, cap, 8, 8, 4)
            self.assertEqual(cap, int(exp["eff_max_loops"]), f"{cid}: cap mismatch")
            self.assertEqual(ouro_mib, int(exp["ouro_1_4b_mib"]), f"{cid}: ouro_mib mismatch")
            self.assertEqual(ouro_ok, parse_bool(exp["ouro_1_4b_ok"]), f"{cid}: ouro_ok mismatch")
            self.assertTrue(ouro_ok, cid)
            self.assertLessEqual(ouro_mib, 760, cid)
            if temp_c >= 45 or jetsam_mib < 850:
                self.assertEqual(cap, 1, cid)
            elif temp_c >= 41 or jetsam_mib < 1200:
                self.assertLessEqual(cap, 2, cid)

    def test_all_lt5_rows_osi_license_ast_and_quarantine_trust_gate(self) -> None:
        lt5_rows = [r for r in self.rows if r[0] == "lt5_osi_license_and_ast_trust_gate"]
        self.assertEqual(len(lt5_rows), 10)
        models_seen = set()
        for _, cid, params_raw, exp_raw in lt5_rows:
            p = parse_kv_pairs(params_raw)
            exp = parse_kv_pairs(exp_raw)
            models_seen.add(p["model"])
            lic = p["license"]
            osi = parse_bool(p["osi"])
            self.assertEqual(osi, lic in OSI_LICENSES, f"{cid}: osi flag mismatch")
            crit = int(p["malicious_crit"])
            custom_code = parse_bool(p["custom_code"])
            signoff = parse_bool(p["manual_signoff"])
            status = p["safety_status"]
            allowed, outcome = py_eval_lt5(lic, crit, custom_code, signoff, status)
            self.assertEqual(allowed, parse_bool(exp["dispatch_allowed"]), f"{cid}: dispatch mismatch")
            self.assertEqual(outcome, exp["outcome"], f"{cid}: outcome mismatch")
            if crit > 0 or (custom_code and not signoff) or status == "quarantined" or not osi:
                self.assertFalse(allowed, f"{cid}: LT5 exclusion violated")
        self.assertTrue(
            {
                "Ouro-1.4B-Thinking",
                "Ouro-2.6B-Thinking",
                "Nanbeige/Nanbeige4.3-3B",
                "cyankiwi/Nanbeige4.3-3B",
                "LFM3-1.7B-Base",
            }.issubset(models_seen)
        )

    def test_live_verified_model_catalog_parity_for_nanbeige_and_lfm3(self) -> None:
        # LFM3-1.7B-Base quarantined exclusion matches live catalog
        lfm3 = catalog.get_model_by_id("lfm3-1.7b-gsq-iq4_xs_rco")
        self.assertIsNotNone(lfm3)
        assert lfm3 is not None
        self.assertIn("quarantined", lfm3.safety_audit_status)
        self.assertFalse(lfm3.recommended_for_production)
        self.assertFalse(lfm3.load_permitted_for_production)

        # cyankiwi/Nanbeige4.3-3B-QAT-HAWQ non-OSI + custom_code matches live catalog
        nanbeige = catalog.get_model_by_id("nanbeige4.3-3b-qat-hawq")
        self.assertIsNotNone(nanbeige)
        assert nanbeige is not None
        self.assertEqual(nanbeige.upstream_repo, "cyankiwi/Nanbeige4.3-3B-QAT-HAWQ")
        self.assertEqual(nanbeige.license_spdx, "cyankiwi-community-model-license-1.0")
        self.assertTrue(nanbeige.requires_custom_code)
        self.assertFalse(nanbeige.recommended_for_production)

    def test_exhaustive_monotonicity_property_grid(self) -> None:
        # Exhaustive LT4 thermal/JetSam monotonicity sweep
        temps = list(range(30, 51))
        jetsams = list(range(700, 1501, 50))
        for j in jetsams:
            caps = [py_effective_max_loops(t, j, 4) for t in temps]
            self.assertEqual(caps, sorted(caps, reverse=True), f"temp non-monotone at jetsam={j}")
        for t in temps:
            caps = [py_effective_max_loops(t, j, 4) for j in jetsams]
            self.assertEqual(caps, sorted(caps), f"jetsam non-monotone at temp={t}")

        # Exhaustive LT3 3^4 raw verdict trajectories x 5 Airlock violation steps
        verdicts = ("refused", "defer", "allow")
        for raws in itertools.product(verdicts, repeat=4):
            for viol_step in range(0, 5):
                viol_kind = "pq_seed_leak" if viol_step > 0 else "none"
                _, trace, _ = py_eval_lt3(
                    "pq_wallet_signing", 4, 990, 850, viol_step, viol_kind, raws
                )
                ranks = [VERDICT_RANK[v] for v in trace]
                self.assertEqual(ranks, sorted(ranks, reverse=True))
                if viol_step > 0:
                    for idx in range(viol_step - 1, 4):
                        self.assertEqual(trace[idx], "refused")


if __name__ == "__main__":
    unittest.main(verbosity=2)
