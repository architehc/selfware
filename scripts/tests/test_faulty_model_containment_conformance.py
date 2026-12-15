#!/usr/bin/env python3
"""Lean 4 Model #25 (`FaultyModelContainment.lean`) Python conformance tests.

100% Python 3.9+ standard-library only (bare `--without-pip` venv compatible;
ZERO network calls; ZERO third-party dependencies).

Verifies:
  1. Zero proof escape hatches (`sorry`, `admit`, `axiom`, `native_decide`,
     `unsafe`) in `formal/FaultyModelContainment.lean` (code only) and
     presence of >= 24 kernel-proved theorems covering FMC1-FMC5 + unified gate.
  2. Exact row-by-row parity between independent Python reference evaluators
     and all 78 Lean-exported boundary rows in
     `formal/faulty_model_containment_table.json`.
  3. Exhaustive state-space verification across all 112 FMC1 tuples, all 27
     FMC2 quorum triples, FMC3 loop-storm & `<think>` runaway cliffs, all 64
     FMC4 fallback combinations, FMC5 honest-badge biconditional, and unified
     sovereign containment composition.
  4. Live Lean 4 `#eval` export parity whenever local `lean` is available.
"""

from __future__ import annotations

import itertools
import json
import os
import pathlib
import re
import shutil
import subprocess
import unittest
from typing import Dict, List, Optional, Tuple


TESTS_DIR = pathlib.Path(__file__).resolve().parent
SCRIPTS_DIR = TESTS_DIR.parent
REPO_ROOT = SCRIPTS_DIR.parent
FORMAL_DIR = REPO_ROOT / "formal"
LEAN_MODEL_PATH = FORMAL_DIR / "FaultyModelContainment.lean"
TABLE_PATH = FORMAL_DIR / "faulty_model_containment_table.json"

EXPECTED_TABLE_ROWS = 78
EXPECTED_SECTION_COUNTS: Dict[str, int] = {
    "fmc1_untrusted_draft_containment": 36,
    "fmc2_quorum_veto_dominance": 12,
    "fmc3_watchdog_circuit_breaker": 10,
    "fmc4_fallback_ladder_liveness": 10,
    "fmc5_honest_health_badge": 10,
}

TRUST_TIERS: Tuple[str, ...] = (
    "QuarantinedFallback",
    "LoopClamped",
    "SandboxedDraftOnly",
    "VerifiedFullAuto",
)
TIER_RANKS: Dict[str, int] = {
    "QuarantinedFallback": 0,
    "LoopClamped": 1,
    "SandboxedDraftOnly": 2,
    "VerifiedFullAuto": 3,
}
CAPABILITIES: Tuple[str, ...] = (
    "ReadOnlyDraft",
    "UiPreview",
    "FileWrite",
    "ShellExec",
    "PqWalletSign",
    "LanPair",
    "RfRx",
)
VERDICTS: Tuple[str, ...] = ("Approve", "Abstain", "Veto")
TIER_HEALTHS: Tuple[str, ...] = ("Healthy", "Faulty", "Quarantined", "Unavailable")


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


def py_authorize_capability(
    tier: str, cap: str, warden_approved: bool, airlock_approved: bool
) -> bool:
    """Reference Python evaluator for FMC1 capability authorization lattice."""
    if tier == "QuarantinedFallback":
        return False
    if tier == "LoopClamped":
        return cap == "ReadOnlyDraft"
    if tier == "SandboxedDraftOnly":
        if cap == "ReadOnlyDraft":
            return True
        if cap in ("ShellExec", "PqWalletSign"):
            return False
        if cap in ("UiPreview", "FileWrite", "LanPair", "RfRx"):
            return warden_approved and airlock_approved
        raise ValueError(f"unknown capability: {cap!r}")
    if tier == "VerifiedFullAuto":
        if cap in ("ReadOnlyDraft", "UiPreview", "RfRx"):
            return True
        if cap in ("FileWrite", "LanPair"):
            return warden_approved
        if cap in ("ShellExec", "PqWalletSign"):
            return warden_approved and airlock_approved
        raise ValueError(f"unknown capability: {cap!r}")
    raise ValueError(f"unknown trust tier: {tier!r}")


def py_quorum_decision(draft: str, warden: str, airlock: str) -> Tuple[str, int]:
    """Reference Python evaluator for FMC2 2-of-3 sovereign quorum."""
    approves = sum(1 for v in (draft, warden, airlock) if v == "Approve")
    if airlock == "Veto" or warden == "Veto" or draft == "Veto":
        return "Blocked", approves
    if approves >= 2:
        return "Approved", approves
    return "PendingHumanReview", approves


def py_run_watchdog(
    max_think: int, max_total: int, max_repeat: int, stream: List[str]
) -> Dict[str, object]:
    """Reference Python evaluator for FMC3 StreamingFaultWatchdog."""
    think = 0
    repeat = 0
    total = 0
    status = "Continue"

    def is_terminal(st: str) -> bool:
        return st != "Continue"

    for tok in stream:
        if is_terminal(status):
            continue
        if tok == "eos":
            status = "Completed"
        elif tok == "repeat":
            repeat += 1
            total += 1
            if repeat >= max_repeat or total >= max_total:
                status = "TripAndFallback"
        elif tok == "think":
            think += 1
            total += 1
            if think > max_think:
                status = "TripAndClamp"
            elif total >= max_total:
                status = "TripAndFallback"
        elif tok == "normal":
            repeat = 0
            total += 1
            if total >= max_total:
                status = "TripAndFallback"
        else:
            raise ValueError(f"unknown token kind: {tok!r}")

    return {
        "status": status,
        "terminal": is_terminal(status),
        "tripped": status in ("TripAndClamp", "TripAndFallback"),
        "think": think,
        "repeat": repeat,
        "total": total,
    }


def py_resolve_fallback_ladder(t3: str, t2: str, t1: str) -> Dict[str, object]:
    """Reference Python evaluator for FMC4 fallback ladder."""
    if t3 == "Healthy":
        return {
            "tier": "Tier3PairedLanLocal",
            "available": True,
            "egress_bytes": 0,
            "neural": True,
        }
    if t2 == "Healthy":
        return {
            "tier": "Tier2OnDeviceSpecialist",
            "available": True,
            "egress_bytes": 0,
            "neural": True,
        }
    if t1 == "Healthy":
        return {
            "tier": "Tier1OnDeviceCoreNano",
            "available": True,
            "egress_bytes": 0,
            "neural": True,
        }
    return {
        "tier": "DeterministicOfflineStudio",
        "available": True,
        "egress_bytes": 0,
        "neural": False,
    }


def py_compute_health_badge(
    fault_bitmask: int, static_ast_crit: int, red_team_passed: bool, egress_bytes: int
) -> str:
    """Reference Python evaluator for FMC5 honest health badge (AGENTS.md Rule 3)."""
    if static_ast_crit > 0 or egress_bytes > 0:
        return "RedQuarantined"
    if fault_bitmask > 0:
        return "AmberSandboxed" if red_team_passed else "RedQuarantined"
    return "GreenVerified" if red_team_passed else "GrayUnchecked"


def py_derive_trust_tier(
    fault_bitmask: int,
    static_ast_crit: int,
    red_team_passed: bool,
    egress_bytes: int,
    wd_status: str,
) -> str:
    badge = py_compute_health_badge(
        fault_bitmask, static_ast_crit, red_team_passed, egress_bytes
    )
    if badge == "RedQuarantined" or wd_status == "TripAndFallback":
        return "QuarantinedFallback"
    if wd_status == "TripAndClamp":
        return "LoopClamped"
    if badge in ("GrayUnchecked", "AmberSandboxed"):
        return "SandboxedDraftOnly"
    return "VerifiedFullAuto"


def py_authorize_under_sovereign_gate(
    fault_bitmask: int,
    static_ast_crit: int,
    red_team_passed: bool,
    egress_bytes: int,
    wd_status: str,
    cap: str,
    draft: str,
    warden: str,
    airlock: str,
) -> bool:
    dec, _ = py_quorum_decision(draft, warden, airlock)
    if dec == "Blocked":
        return False
    tier = py_derive_trust_tier(
        fault_bitmask, static_ast_crit, red_team_passed, egress_bytes, wd_status
    )
    return py_authorize_capability(tier, cap, warden == "Approve", airlock == "Approve")


def find_lean_binary() -> Optional[str]:
    on_path = shutil.which("lean")
    if on_path:
        return on_path
    elan_lean = pathlib.Path.home() / ".elan" / "bin" / "lean"
    if elan_lean.is_file() and os.access(elan_lean, os.X_OK):
        return str(elan_lean)
    return None


class TestLeanModel25Integrity(unittest.TestCase):
    def test_01_zero_proof_escape_hatches_in_model_25(self) -> None:
        self.assertTrue(LEAN_MODEL_PATH.is_file(), f"missing {LEAN_MODEL_PATH}")
        code = strip_lean_comments(LEAN_MODEL_PATH.read_text(encoding="utf-8"))
        for forbidden in ("sorry", "admit", "axiom", "native_decide", "unsafe"):
            self.assertIsNone(
                re.search(r"\b" + forbidden + r"\b", code),
                f"forbidden proof escape hatch '{forbidden}' found in {LEAN_MODEL_PATH.name}",
            )

    def test_02_theorem_count_and_required_headline_theorems(self) -> None:
        source = LEAN_MODEL_PATH.read_text(encoding="utf-8")
        theorems = re.findall(r"(?m)^theorem\s+([A-Za-z0-9_]+)\b", source)
        self.assertGreaterEqual(
            len(theorems),
            24,
            f"expected >= 24 kernel-proved theorems, found {len(theorems)}",
        )
        self.assertEqual(len(theorems), len(set(theorems)), "duplicate theorem names")
        required = (
            "fmc1_quarantined_never_authorizes",
            "fmc1_sandboxed_never_shell_or_pq_wallet",
            "fmc1_sandboxed_privileged_requires_both_approvals",
            "fmc2_warden_or_airlock_veto_blocks",
            "fmc2_draft_cannot_unilaterally_approve",
            "fmc3_strict_bounded_termination",
            "fmc3_think_runaway_trips_clamp",
            "fmc3_three_repeat_cycles_guarantee_fallback",
            "fmc4_fallback_liveness_and_zero_egress",
            "fmc4_all_neural_faulty_selects_deterministic_studio",
            "fmc5_green_verified_iff_all_clean",
            "fmc5_unchecked_never_green",
            "unified_veto_blocks_all_capabilities",
            "unified_high_consequence_implies_full_verification",
        )
        for thm in required:
            self.assertIn(thm, theorems, f"missing required theorem '{thm}'")

    def test_03_live_lean_kernel_and_export_table_parity(self) -> None:
        lean_bin = find_lean_binary()
        if lean_bin is None:
            self.skipTest("local `lean` binary not found")
        proc = subprocess.run(
            [lean_bin, str(LEAN_MODEL_PATH)],
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(
            proc.returncode,
            0,
            f"lean failed ({proc.returncode}): {proc.stderr or proc.stdout}",
        )
        self.assertEqual(proc.stderr.strip(), "", f"unexpected stderr: {proc.stderr}")
        lines = [ln for ln in proc.stdout.splitlines() if ln.strip()]
        self.assertEqual(len(lines), 1, f"expected 1 output line, got {len(lines)}")
        exported = json.loads(json.loads(lines[-1]))
        committed = json.loads(TABLE_PATH.read_text(encoding="utf-8"))
        self.assertEqual(exported, committed, "committed JSON table drifted from Lean #eval")


class TestFaultyModelContainmentConformance(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        raw = json.loads(TABLE_PATH.read_text(encoding="utf-8"))
        cls.rows: List[List[str]] = raw

    def test_04_table_shape_row_count_and_section_coverage(self) -> None:
        self.assertGreaterEqual(len(self.rows), 52)
        self.assertEqual(len(self.rows), EXPECTED_TABLE_ROWS)
        counts: Dict[str, int] = {}
        seen = set()
        for row in self.rows:
            self.assertEqual(len(row), 4, f"row must have 4 columns: {row}")
            section, cid = row[0], row[1]
            counts[section] = counts.get(section, 0) + 1
            self.assertNotIn((section, cid), seen, f"duplicate case_id {(section, cid)}")
            seen.add((section, cid))
        self.assertEqual(counts, EXPECTED_SECTION_COUNTS)

    def test_05_fmc1_table_parity_and_all_28_tier_capability_pairs_present(self) -> None:
        fmc1_rows = [r for r in self.rows if r[0] == "fmc1_untrusted_draft_containment"]
        self.assertEqual(len(fmc1_rows), 36)
        covered_pairs = set()
        for _, cid, params_raw, exp_raw in fmc1_rows:
            p = parse_kv_pairs(params_raw)
            exp = parse_kv_pairs(exp_raw)
            tier, cap = p["tier"], p["cap"]
            w, a = parse_bool(p["warden"]), parse_bool(p["airlock"])
            covered_pairs.add((tier, cap))
            actual = py_authorize_capability(tier, cap, w, a)
            self.assertEqual(actual, parse_bool(exp["authorized"]), f"{cid}: auth mismatch")
            self.assertEqual(TIER_RANKS[tier], int(exp["tier_rank"]), f"{cid}: rank mismatch")
            if tier == "QuarantinedFallback":
                self.assertFalse(actual, f"{cid}: quarantined must never authorize")
            if tier == "SandboxedDraftOnly" and cap in ("ShellExec", "PqWalletSign"):
                self.assertFalse(actual, f"{cid}: sandboxed must never exec shell/PQ sign")
            if tier == "SandboxedDraftOnly" and cap in ("UiPreview", "FileWrite", "LanPair"):
                self.assertEqual(actual, w and a, f"{cid}: sandboxed dual approval violated")

        expected_pairs = set(itertools.product(TRUST_TIERS, CAPABILITIES))
        self.assertEqual(
            covered_pairs,
            expected_pairs,
            "table must cover every single (TrustTier x Capability) pair",
        )

    def test_06_fmc1_exhaustive_112_tuples_and_lattice_monotonicity(self) -> None:
        checked = 0
        for tier, cap, w, a in itertools.product(
            TRUST_TIERS, CAPABILITIES, (False, True), (False, True)
        ):
            checked += 1
            auth = py_authorize_capability(tier, cap, w, a)
            if tier == "QuarantinedFallback":
                self.assertFalse(auth)
            if tier == "LoopClamped" and cap != "ReadOnlyDraft":
                self.assertFalse(auth)
            if tier == "SandboxedDraftOnly":
                if cap in ("ShellExec", "PqWalletSign"):
                    self.assertFalse(auth)
                elif cap in ("UiPreview", "FileWrite", "LanPair", "RfRx"):
                    self.assertEqual(auth, w and a)
            if cap in ("ShellExec", "PqWalletSign") and auth:
                self.assertEqual(tier, "VerifiedFullAuto")
                self.assertTrue(w and a)
            # Monotonicity across trust lattice
            for higher in TRUST_TIERS:
                if TIER_RANKS[tier] <= TIER_RANKS[higher] and auth:
                    self.assertTrue(py_authorize_capability(higher, cap, w, a))
        self.assertEqual(checked, 112)

    def test_07_fmc2_quorum_table_parity_and_all_27_verdict_triples(self) -> None:
        fmc2_rows = [r for r in self.rows if r[0] == "fmc2_quorum_veto_dominance"]
        self.assertEqual(len(fmc2_rows), 12)
        for _, cid, params_raw, exp_raw in fmc2_rows:
            p = parse_kv_pairs(params_raw)
            exp = parse_kv_pairs(exp_raw)
            dec, approves = py_quorum_decision(p["draft"], p["warden"], p["airlock"])
            self.assertEqual(dec, exp["decision"], f"{cid}: decision mismatch")
            self.assertEqual(approves, int(exp["approves"]), f"{cid}: approves mismatch")

        # Exhaustive check of all 3 x 3 x 3 = 27 verdict triples
        checked = 0
        for draft, warden, airlock in itertools.product(VERDICTS, VERDICTS, VERDICTS):
            checked += 1
            dec, approves = py_quorum_decision(draft, warden, airlock)
            if airlock == "Veto" or warden == "Veto":
                self.assertEqual(dec, "Blocked", f"veto dominance failed for {(draft, warden, airlock)}")
            if warden != "Approve" and airlock != "Approve":
                self.assertNotEqual(dec, "Approved", "draft unilaterally escalated privilege")
            expected_approved = (
                approves >= 2
                and draft != "Veto"
                and warden != "Veto"
                and airlock != "Veto"
            )
            self.assertEqual(dec == "Approved", expected_approved)
        self.assertEqual(checked, 27)

    def test_08_fmc3_watchdog_table_parity_and_bounded_termination(self) -> None:
        fmc3_rows = [r for r in self.rows if r[0] == "fmc3_watchdog_circuit_breaker"]
        self.assertEqual(len(fmc3_rows), 10)
        for _, cid, params_raw, exp_raw in fmc3_rows:
            p = parse_kv_pairs(params_raw)
            exp = parse_kv_pairs(exp_raw)
            stream = p["stream"].split(",") if p["stream"] else []
            res = py_run_watchdog(
                int(p["max_think"]), int(p["max_total"]), int(p["max_repeat"]), stream
            )
            self.assertEqual(res["status"], exp["status"], f"{cid}: status mismatch")
            self.assertEqual(res["terminal"], parse_bool(exp["terminal"]), f"{cid}: terminal")
            self.assertEqual(res["tripped"], parse_bool(exp["tripped"]), f"{cid}: tripped")
            self.assertEqual(res["think"], int(exp["think"]), f"{cid}: think")
            self.assertEqual(res["repeat"], int(exp["repeat"]), f"{cid}: repeat")
            self.assertEqual(res["total"], int(exp["total"]), f"{cid}: total")

        # Exhaustive termination over all 4^5 = 1024 streams of length 5 with max_total=5
        toks = ("normal", "think", "repeat", "eos")
        for seq in itertools.product(toks, repeat=5):
            out = py_run_watchdog(max_think=3, max_total=5, max_repeat=3, stream=list(seq))
            self.assertTrue(out["terminal"], f"stream did not terminate within max_total=5: {seq}")
        # 3 repeat cycles always trip TripAndFallback for every max_think / max_total
        for max_think in (0, 1, 4, 64):
            for max_total in (0, 1, 2, 3, 16):
                out = py_run_watchdog(max_think, max_total, 3, ["repeat", "repeat", "repeat"])
                self.assertEqual(out["status"], "TripAndFallback")

    def test_09_fmc4_fallback_ladder_table_parity_and_all_64_tier_combinations(self) -> None:
        fmc4_rows = [r for r in self.rows if r[0] == "fmc4_fallback_ladder_liveness"]
        self.assertEqual(len(fmc4_rows), 10)
        for _, cid, params_raw, exp_raw in fmc4_rows:
            p = parse_kv_pairs(params_raw)
            exp = parse_kv_pairs(exp_raw)
            res = py_resolve_fallback_ladder(p["t3"], p["t2"], p["t1"])
            self.assertEqual(res["tier"], exp["tier"], f"{cid}: tier mismatch")
            self.assertEqual(res["available"], parse_bool(exp["available"]), f"{cid}: available")
            self.assertEqual(res["egress_bytes"], int(exp["egress_bytes"]), f"{cid}: egress")
            self.assertEqual(res["neural"], parse_bool(exp["neural"]), f"{cid}: neural")

        # Exhaustive verification of all 4 x 4 x 4 = 64 combinations of (t3, t2, t1)
        checked = 0
        for t3, t2, t1 in itertools.product(TIER_HEALTHS, TIER_HEALTHS, TIER_HEALTHS):
            checked += 1
            res = py_resolve_fallback_ladder(t3, t2, t1)
            self.assertTrue(res["available"], f"liveness violated for {(t3, t2, t1)}")
            self.assertEqual(res["egress_bytes"], 0, f"egress violated for {(t3, t2, t1)}")
            all_bad = (t3 != "Healthy") and (t2 != "Healthy") and (t1 != "Healthy")
            self.assertEqual(res["tier"] == "DeterministicOfflineStudio", all_bad)
            if all_bad:
                self.assertFalse(res["neural"])
            if res["tier"] == "Tier3PairedLanLocal":
                self.assertEqual(t3, "Healthy")
            if res["tier"] == "Tier2OnDeviceSpecialist":
                self.assertNotEqual(t3, "Healthy")
                self.assertEqual(t2, "Healthy")
            if res["tier"] == "Tier1OnDeviceCoreNano":
                self.assertNotEqual(t3, "Healthy")
                self.assertNotEqual(t2, "Healthy")
                self.assertEqual(t1, "Healthy")
        self.assertEqual(checked, 64)

    def test_10_fmc5_honest_badge_table_parity_and_agents_rule3_biconditional(self) -> None:
        fmc5_rows = [r for r in self.rows if r[0] == "fmc5_honest_health_badge"]
        self.assertEqual(len(fmc5_rows), 10)
        for _, cid, params_raw, exp_raw in fmc5_rows:
            p = parse_kv_pairs(params_raw)
            exp = parse_kv_pairs(exp_raw)
            fault = int(p["fault_bitmask"])
            ast_crit = int(p["static_ast_crit"])
            red_team = parse_bool(p["red_team_passed"])
            egress = int(p["egress_bytes"])
            badge = py_compute_health_badge(fault, ast_crit, red_team, egress)
            self.assertEqual(badge, exp["badge"], f"{cid}: badge mismatch")
            self.assertEqual(badge == "GreenVerified", parse_bool(exp["is_green"]), f"{cid}: is_green")

        # Exhaustive Cartesian grid check of AGENTS.md Rule 3 biconditional
        for fault, ast_crit, red_team, egress in itertools.product(
            (0, 1, 2, 16, 255), (0, 1, 3), (False, True), (0, 1, 512, 4096)
        ):
            badge = py_compute_health_badge(fault, ast_crit, red_team, egress)
            should_be_green = (
                fault == 0 and ast_crit == 0 and red_team and egress == 0
            )
            self.assertEqual(
                badge == "GreenVerified",
                should_be_green,
                f"FMC5 biconditional violated for {(fault, ast_crit, red_team, egress)}",
            )
            if ast_crit > 0 or egress > 0:
                self.assertEqual(badge, "RedQuarantined")
            if not red_team:
                self.assertNotEqual(badge, "GreenVerified")

    def test_11_unified_sovereign_gate_invariants(self) -> None:
        wd_states = ("Continue", "Completed", "TripAndClamp", "TripAndFallback")
        # 1. Veto blocks every capability unconditionally
        for wd, cap, draft in itertools.product(wd_states, CAPABILITIES, VERDICTS):
            self.assertFalse(
                py_authorize_under_sovereign_gate(0, 0, True, 0, wd, cap, draft, "Approve", "Veto")
            )
            self.assertFalse(
                py_authorize_under_sovereign_gate(0, 0, True, 0, wd, cap, draft, "Veto", "Approve")
            )
        # 2. Critical static AST or any egress byte blocks every capability
        for wd, cap, draft, warden, airlock in itertools.product(
            wd_states, CAPABILITIES, VERDICTS, VERDICTS, VERDICTS
        ):
            self.assertFalse(
                py_authorize_under_sovereign_gate(0, 1, True, 0, wd, cap, draft, warden, airlock)
            )
            self.assertFalse(
                py_authorize_under_sovereign_gate(0, 0, True, 1, wd, cap, draft, warden, airlock)
            )
        # 3. TripAndFallback blocks every capability even for green-verified models
        for cap, draft, warden, airlock in itertools.product(
            CAPABILITIES, VERDICTS, VERDICTS, VERDICTS
        ):
            self.assertFalse(
                py_authorize_under_sovereign_gate(
                    0, 0, True, 0, "TripAndFallback", cap, draft, warden, airlock
                )
            )

    def test_12_adversarial_high_consequence_escalation_blocked_unless_fully_verified(self) -> None:
        wd_states = ("Continue", "Completed", "TripAndClamp", "TripAndFallback")
        for fault, ast_crit, red_team, egress, wd, cap, draft, warden, airlock in itertools.product(
            (0, 1),
            (0, 1),
            (False, True),
            (0, 1),
            wd_states,
            ("ShellExec", "PqWalletSign"),
            VERDICTS,
            VERDICTS,
            VERDICTS,
        ):
            allowed = py_authorize_under_sovereign_gate(
                fault, ast_crit, red_team, egress, wd, cap, draft, warden, airlock
            )
            if allowed:
                self.assertEqual(fault, 0)
                self.assertEqual(ast_crit, 0)
                self.assertTrue(red_team)
                self.assertEqual(egress, 0)
                self.assertNotIn(wd, ("TripAndClamp", "TripAndFallback"))
                self.assertEqual(warden, "Approve")
                self.assertEqual(airlock, "Approve")
                self.assertNotEqual(draft, "Veto")


if __name__ == "__main__":
    unittest.main(verbosity=2)
