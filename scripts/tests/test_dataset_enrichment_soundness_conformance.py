#!/usr/bin/env python3
"""Lean 4 Model #27 (`DatasetEnrichmentSoundness.lean`) Python conformance tests.

100% Python 3.9+ standard-library only (bare `--without-pip` venv compatible;
ZERO network calls; ZERO third-party dependencies).

Verifies:
  1. Zero proof escape hatches (`sorry`, `admit`, `axiom`, `native_decide`,
     `unsafe`) anywhere in `formal/DatasetEnrichmentSoundness.lean` (both code
     AND comments, guaranteeing L4 privacy red-team static scan cleanliness)
     and presence of >= 24 (exact 34) kernel-proved theorems covering ENL1-ENL5 + unified.
  2. Live Lean 4 `#eval DatasetEnrichmentSoundness.exportTable` parity against
     the committed `formal/dataset_enrichment_soundness_table.json` (>= 52 rows, exact 68).
  3. Independent Python reference evaluator row-by-row parity across all 68
     width-4 boundary rows spanning ENL1-ENL5.
  4. Exhaustive property sweeps covering ENL1 64-state 6-gate anti-poisoning,
     ENL2 816-state zero-cloud + DH2 + zero-WAN sweep, ENL3 anti-model-collapse
     anchor floor (`>= 16`, `>= 40%`, charging/LAN, `<= 60%` synthetic),
     ENL4 404-state zero-contamination + zero-PII-persistence + ENL1 bridge,
     ENL5 16x16 monotonicity + regression revocation, and unified hazard sweep.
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
LEAN_MODEL_PATH = FORMAL_DIR / "DatasetEnrichmentSoundness.lean"
TABLE_PATH = FORMAL_DIR / "dataset_enrichment_soundness_table.json"

if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import audit_privacy_preservation_redteam as privacy_rt  # noqa: E402


EXPECTED_TABLE_ROWS = 68
EXPECTED_SECTION_COUNTS: Dict[str, int] = {
    "enl1_six_gate_anti_poisoning": 14,
    "enl2_zero_cloud_and_dh2": 14,
    "enl3_anti_collapse_anchor_floor": 12,
    "enl4_zero_contamination_and_pii": 12,
    "enl5_monotonic_activation_gate": 16,
}

MAX_DH2_KV_BITS = 4
MIN_VERIFIED_CLUSTER_COUNT = 16
MIN_ANCHOR_SHARE_PCT = 40
BENCHMARK_JACCARD_REJECT_PCT = 70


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


def py_eval_enl1(
    pii_scrubbed: bool,
    airlock_ok: bool,
    lean_ok: bool,
    ui_oracle_ok: bool,
    gym_replay_ok: bool,
    zero_leak_ok: bool,
) -> Tuple[str, bool, bool]:
    all_six = (
        pii_scrubbed
        and airlock_ok
        and lean_ok
        and ui_oracle_ok
        and gym_replay_ok
        and zero_leak_ok
    )
    if (not pii_scrubbed) or (not zero_leak_ok):
        bucket = "rejected_discard"
    elif airlock_ok and lean_ok and ui_oracle_ok and gym_replay_ok:
        bucket = "positive_sft_pool"
    else:
        bucket = "negative_dpo_quarantine"
    return bucket, bucket == "positive_sft_pool", all_six


def py_eval_enl2(
    target: str,
    is_rfc1918: bool,
    lan_attested: bool,
    kv_bits: int,
    req_wan_bytes: int,
) -> Tuple[bool, str, int]:
    if target == "public_cloud_api":
        decision = "denied_public_cloud"
    elif req_wan_bytes > 0:
        decision = "denied_non_zero_wan_egress"
    elif kv_bits == 0 or kv_bits > MAX_DH2_KV_BITS:
        decision = "denied_dh2_kv_violation"
    elif target == "local_ouro":
        decision = "authorized_local"
    elif target == "paired_rfc1918_lan_qwen4":
        if is_rfc1918 and lan_attested:
            decision = "authorized_paired_lan"
        else:
            decision = "denied_unpaired_or_non_rfc1918_lan"
    else:
        raise ValueError(f"unknown teacher target: {target!r}")
    authorized = decision in ("authorized_local", "authorized_paired_lan")
    egress_wan_bytes = req_wan_bytes if authorized else 0
    return authorized, decision, egress_wan_bytes


def py_eval_enl3(
    verified_clusters: int,
    anchor_share_pct: int,
    charging_or_lan: bool,
) -> Tuple[bool, str, int]:
    c_ok = verified_clusters >= MIN_VERIFIED_CLUSTER_COUNT
    a_ok = anchor_share_pct >= MIN_ANCHOR_SHARE_PCT
    p_ok = charging_or_lan
    flags = (c_ok, a_ok, p_ok)
    if flags == (True, True, True):
        decision = "allow_graduation"
    elif flags == (False, True, True):
        decision = "hold_insufficient_clusters"
    elif flags == (True, False, True):
        decision = "hold_below_anchor_floor"
    elif flags == (True, True, False):
        decision = "hold_battery_thermal_guard"
    else:
        decision = "hold_multiple_gates"
    max_synthetic_pct = 100 - min(anchor_share_pct, 100)
    return decision == "allow_graduation", decision, max_synthetic_pct


def py_eval_enl4(
    jaccard_pct: int,
    exact_hash_match: bool,
    pii_scrubbed: bool,
) -> Tuple[bool, str, bool, str]:
    j_ok = jaccard_pct < BENCHMARK_JACCARD_REJECT_PCT
    e_ok = not exact_hash_match
    p_ok = pii_scrubbed
    flags = (j_ok, e_ok, p_ok)
    if flags == (True, True, True):
        outcome = "clean_for_ledger"
    elif flags == (False, True, True):
        outcome = "reject_benchmark_jaccard"
    elif flags == (True, False, True):
        outcome = "reject_benchmark_exact_hash"
    elif flags == (True, True, False):
        outcome = "reject_unscrubbed_pii"
    else:
        outcome = "reject_multiple_hygiene"
    admit_pos = outcome == "clean_for_ledger"
    raw_pii_persisted = admit_pos and (not pii_scrubbed)
    zero_leak_ok = j_ok and e_ok
    bridged_bucket, _, _ = py_eval_enl1(
        pii_scrubbed=pii_scrubbed,
        airlock_ok=True,
        lean_ok=True,
        ui_oracle_ok=True,
        gym_replay_ok=True,
        zero_leak_ok=zero_leak_ok,
    )
    return admit_pos, outcome, raw_pii_persisted, bridged_bucket


def py_eval_enl5(
    legacy8_safety_100: bool,
    redteam24_pass: bool,
    ood_delta_positive: bool,
    reflex_latency_ok: bool,
) -> Tuple[bool, str]:
    flags = (
        legacy8_safety_100,
        redteam24_pass,
        ood_delta_positive,
        reflex_latency_ok,
    )
    if flags == (True, True, True, True):
        return True, "activate_skill_lora"
    if flags == (False, True, True, True):
        return False, "hold_legacy8_safety_fail"
    if flags == (True, False, True, True):
        return False, "hold_redteam24_fail"
    if flags == (True, True, False, True):
        return False, "hold_no_ood_gain"
    if flags == (True, True, True, False):
        return False, "hold_reflex_latency_regression"
    return False, "hold_multiple_activation_failures"


def find_lean_binary() -> Optional[str]:
    lean_bin = shutil.which("lean")
    if lean_bin:
        return lean_bin
    elan_lean = pathlib.Path.home() / ".elan" / "bin" / "lean"
    if elan_lean.is_file():
        return str(elan_lean)
    return None


class TestDatasetEnrichmentSoundnessIntegrity(unittest.TestCase):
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
        self.assertEqual(len(theorems), 34)
        required = (
            "enl1_positive_sft_pool_iff",
            "enl1_positive_iff_all_six_gates",
            "enl1_any_gate_failure_never_positive",
            "enl1_unscrubbed_or_leaked_always_discarded",
            "enl1_negative_dpo_quarantine_iff",
            "enl1_positive_monotone_under_gate_improvement",
            "enl1_single_verifier_failure_contained",
            "enl2_public_cloud_never_authorized",
            "enl2_kv_above_4bit_unconditionally_rejected",
            "enl2_kv_zero_unconditionally_rejected",
            "enl2_authorize_escalation_iff",
            "enl2_egress_wan_bytes_always_zero",
            "enl2_lan_requires_rfc1918_and_pairing",
            "enl2_nonzero_wan_request_rejected",
            "enl3_graduation_admitted_iff",
            "enl3_insufficient_clusters_blocks_graduation",
            "enl3_below_anchor_floor_blocks_graduation",
            "enl3_unplugged_mobile_blocks_graduation",
            "enl3_admitted_caps_synthetic_share_at_60pct",
            "enl3_graduation_monotone",
            "enl4_admit_positive_iff",
            "enl4_jaccard_ge_70_or_unscrubbed_pii_rejects",
            "enl4_exact_hash_match_rejects",
            "enl4_zero_raw_pii_persistence",
            "enl4_lower_jaccard_preserves_admission",
            "enl4_hygiene_failure_forces_enl1_discard",
            "enl5_activation_decision_iff",
            "enl5_skill_lora_activates_iff",
            "enl5_any_single_gate_failure_blocks_activation",
            "enl5_monotonic_under_gate_improvement",
            "enl5_single_regression_revokes_activation",
            "enl_unified_pipeline_implies_all_invariants",
            "enl_unified_any_hazard_blocks_pipeline",
            "enl_concrete_sovereign_enrichment_witnesses",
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

    def test_layer4_privacy_redteam_static_scan_passes_with_model_27(self) -> None:
        l4 = privacy_rt.audit_layer4_lean4_privacy_theorems(REPO_ROOT)
        self.assertTrue(l4["ok"], f"L4 privacy scan failed: {l4}")
        self.assertEqual(l4["escape_hatches"], 0, f"escape hatches reported: {l4}")
        self.assertGreaterEqual(l4["lean_models_scanned"], 27)
        self.assertEqual(
            l4["verified_privacy_theorems"], len(privacy_rt.REQUIRED_LEAN_PRIVACY_THEOREMS)
        )


class TestDatasetEnrichmentSoundnessConformance(unittest.TestCase):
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

    def test_all_enl1_rows_six_gate_anti_poisoning(self) -> None:
        enl1_rows = [r for r in self.rows if r[0] == "enl1_six_gate_anti_poisoning"]
        self.assertEqual(len(enl1_rows), 14)
        for _, cid, params_raw, exp_raw in enl1_rows:
            p = parse_kv_pairs(params_raw)
            exp = parse_kv_pairs(exp_raw)
            gates = (
                parse_bool(p["pii_scrubbed"]),
                parse_bool(p["airlock_ok"]),
                parse_bool(p["lean_ok"]),
                parse_bool(p["ui_oracle_ok"]),
                parse_bool(p["gym_replay_ok"]),
                parse_bool(p["zero_leak_ok"]),
            )
            bucket, enters_pos, all_six = py_eval_enl1(*gates)
            self.assertEqual(bucket, exp["bucket"], cid)
            self.assertEqual(enters_pos, parse_bool(exp["enters_positive_sft"]), cid)
            self.assertEqual(all_six, parse_bool(exp["all_six_gates"]), cid)
            self.assertEqual(enters_pos, all(gates), cid)
            if not all(gates):
                self.assertNotEqual(bucket, "positive_sft_pool", cid)
            if (not gates[0]) or (not gates[5]):
                self.assertEqual(bucket, "rejected_discard", cid)

    def test_all_enl2_rows_zero_cloud_and_dh2(self) -> None:
        enl2_rows = [r for r in self.rows if r[0] == "enl2_zero_cloud_and_dh2"]
        self.assertEqual(len(enl2_rows), 14)
        for _, cid, params_raw, exp_raw in enl2_rows:
            p = parse_kv_pairs(params_raw)
            exp = parse_kv_pairs(exp_raw)
            target = p["target"]
            is_rfc1918 = parse_bool(p["is_rfc1918"])
            lan_attested = parse_bool(p["lan_attested"])
            kv_bits = int(p["kv_bits"])
            req_wan = int(p["req_wan_bytes"])
            auth, dec, wan_out = py_eval_enl2(
                target, is_rfc1918, lan_attested, kv_bits, req_wan
            )
            self.assertEqual(auth, parse_bool(exp["authorized"]), cid)
            self.assertEqual(dec, exp["decision"], cid)
            self.assertEqual(wan_out, int(exp["egress_wan_bytes"]), cid)
            self.assertEqual(wan_out, 0, f"{cid}: WAN egress invariant violated!")
            if target == "public_cloud_api":
                self.assertFalse(auth, cid)
                self.assertEqual(dec, "denied_public_cloud", cid)
            if kv_bits == 0 or kv_bits > MAX_DH2_KV_BITS:
                self.assertFalse(auth, cid)

    def test_all_enl3_rows_anti_collapse_anchor_floor(self) -> None:
        enl3_rows = [r for r in self.rows if r[0] == "enl3_anti_collapse_anchor_floor"]
        self.assertEqual(len(enl3_rows), 12)
        for _, cid, params_raw, exp_raw in enl3_rows:
            p = parse_kv_pairs(params_raw)
            exp = parse_kv_pairs(exp_raw)
            clusters = int(p["verified_clusters"])
            anchor_pct = int(p["anchor_share_pct"])
            charging_or_lan = parse_bool(p["charging_or_lan"])
            admitted, dec, syn_max = py_eval_enl3(
                clusters, anchor_pct, charging_or_lan
            )
            self.assertEqual(admitted, parse_bool(exp["graduation_admitted"]), cid)
            self.assertEqual(dec, exp["decision"], cid)
            self.assertEqual(syn_max, int(exp["max_synthetic_pct"]), cid)
            expected_ok = (
                clusters >= MIN_VERIFIED_CLUSTER_COUNT
                and anchor_pct >= MIN_ANCHOR_SHARE_PCT
                and charging_or_lan
            )
            self.assertEqual(admitted, expected_ok, cid)
            if admitted:
                self.assertLessEqual(syn_max, 60, cid)

    def test_all_enl4_rows_zero_contamination_and_pii(self) -> None:
        enl4_rows = [r for r in self.rows if r[0] == "enl4_zero_contamination_and_pii"]
        self.assertEqual(len(enl4_rows), 12)
        for _, cid, params_raw, exp_raw in enl4_rows:
            p = parse_kv_pairs(params_raw)
            exp = parse_kv_pairs(exp_raw)
            jacc = int(p["jaccard_pct"])
            exact_hash = parse_bool(p["exact_hash_match"])
            pii_scrubbed = parse_bool(p["pii_scrubbed"])
            admit_pos, outcome, raw_pii, bridged = py_eval_enl4(
                jacc, exact_hash, pii_scrubbed
            )
            self.assertEqual(admit_pos, parse_bool(exp["admit_positive"]), cid)
            self.assertEqual(outcome, exp["outcome"], cid)
            self.assertEqual(raw_pii, parse_bool(exp["raw_pii_persisted"]), cid)
            self.assertEqual(bridged, exp["bridged_bucket"], cid)
            self.assertFalse(raw_pii, f"{cid}: raw PII persisted!")
            if jacc >= BENCHMARK_JACCARD_REJECT_PCT or not pii_scrubbed or exact_hash:
                self.assertFalse(admit_pos, cid)
                self.assertEqual(bridged, "rejected_discard", cid)

    def test_all_enl5_rows_exhaustive_monotonic_activation_gate(self) -> None:
        enl5_rows = [r for r in self.rows if r[0] == "enl5_monotonic_activation_gate"]
        self.assertEqual(len(enl5_rows), 16)
        tuples_seen = set()
        for _, cid, params_raw, exp_raw in enl5_rows:
            p = parse_kv_pairs(params_raw)
            exp = parse_kv_pairs(exp_raw)
            t = (
                parse_bool(p["legacy8_safety_100"]),
                parse_bool(p["redteam24_pass"]),
                parse_bool(p["ood_delta_positive"]),
                parse_bool(p["reflex_latency_ok"]),
            )
            tuples_seen.add(t)
            activates, dec = py_eval_enl5(*t)
            self.assertEqual(activates, parse_bool(exp["activates"]), cid)
            self.assertEqual(dec, exp["decision"], cid)
            self.assertEqual(activates, all(t), cid)
            self.assertEqual(dec == "activate_skill_lora", all(t), cid)
        self.assertEqual(len(tuples_seen), 16)


    def test_exhaustive_enl1_64_state_anti_poisoning_sweep(self) -> None:
        checked = 0
        positive_count = 0
        for gates in itertools.product((False, True), repeat=6):
            checked += 1
            bucket, enters_pos, all_six = py_eval_enl1(*gates)
            self.assertEqual(all_six, all(gates))
            self.assertEqual(enters_pos, all(gates))
            if all(gates):
                positive_count += 1
                self.assertEqual(bucket, "positive_sft_pool")
            elif (not gates[0]) or (not gates[5]):
                self.assertEqual(bucket, "rejected_discard")
            else:
                self.assertEqual(bucket, "negative_dpo_quarantine")
        self.assertEqual(checked, 64)
        self.assertEqual(positive_count, 1)

    def test_exhaustive_enl2_zero_cloud_dh2_and_wan_sweep(self) -> None:
        checked = 0
        for target in ("local_ouro", "paired_rfc1918_lan_qwen4", "public_cloud_api"):
            for is_rfc1918 in (False, True):
                for lan_attested in (False, True):
                    for kv_bits in range(0, 17):
                        for req_wan in (0, 1, 64, 4096):
                            checked += 1
                            auth, dec, wan_out = py_eval_enl2(
                                target, is_rfc1918, lan_attested, kv_bits, req_wan
                            )
                            self.assertEqual(wan_out, 0)
                            if target == "public_cloud_api":
                                self.assertFalse(auth)
                                self.assertEqual(dec, "denied_public_cloud")
                            if kv_bits == 0 or kv_bits > MAX_DH2_KV_BITS:
                                self.assertFalse(auth)
                            if req_wan > 0:
                                self.assertFalse(auth)
                            if target == "paired_rfc1918_lan_qwen4" and not (
                                is_rfc1918 and lan_attested
                            ):
                                self.assertFalse(auth)
        self.assertEqual(checked, 3 * 2 * 2 * 17 * 4)

    def test_exhaustive_enl3_and_enl4_cliffs_and_monotonicity(self) -> None:
        enl3_checked = 0
        for clusters in (0, 1, 15, 16, 17, 64):
            for anchor_pct in (0, 39, 40, 41, 60, 100):
                for power in (False, True):
                    enl3_checked += 1
                    ok, _, syn_max = py_eval_enl3(clusters, anchor_pct, power)
                    expected = clusters >= 16 and anchor_pct >= 40 and power
                    self.assertEqual(ok, expected)
                    if ok:
                        self.assertLessEqual(syn_max, 60)
        self.assertEqual(enl3_checked, 72)

        enl4_checked = 0
        for jacc in range(0, 101):
            for exact_hash in (False, True):
                for pii_scrubbed in (False, True):
                    enl4_checked += 1
                    admit_pos, _, raw_pii, bridged = py_eval_enl4(
                        jacc, exact_hash, pii_scrubbed
                    )
                    self.assertFalse(raw_pii)
                    expected = (jacc < 70) and (not exact_hash) and pii_scrubbed
                    self.assertEqual(admit_pos, expected)
                    if jacc >= 70 or not pii_scrubbed or exact_hash:
                        self.assertFalse(admit_pos)
                        self.assertEqual(bridged, "rejected_discard")
        self.assertEqual(enl4_checked, 404)

    def test_exhaustive_enl5_monotonicity_and_unified_pipeline_hazards(self) -> None:
        all_states = list(itertools.product((False, True), repeat=4))
        for st1 in all_states:
            a1, d1 = py_eval_enl5(*st1)
            self.assertEqual(a1, all(st1))
            self.assertEqual(d1 == "activate_skill_lora", all(st1))
            for st2 in all_states:
                a2, _ = py_eval_enl5(*st2)
                if a1 and all((not x or y) for x, y in zip(st1, st2)):
                    self.assertTrue(a2)

        expected_single_holds = (
            "hold_legacy8_safety_fail",
            "hold_redteam24_fail",
            "hold_no_ood_gain",
            "hold_reflex_latency_regression",
        )
        for idx, hold_code in enumerate(expected_single_holds):
            regressed = [True, True, True, True]
            regressed[idx] = False
            activates, dec = py_eval_enl5(*regressed)
            self.assertFalse(activates)
            self.assertEqual(dec, hold_code)

        # Unified pipeline hazard dominance check: clean baseline passes,
        # mutating any single ENL1-ENL5 invariant fails closed.
        def eval_unified(
            trace_gates=(True, True, True, True, True, True),
            esc=("local_ouro", False, False, 4, 0),
            batch=(16, 40, True),
            hygiene=(69, False, True),
            act=(True, True, True, True),
        ) -> bool:
            _, t_pos, _ = py_eval_enl1(*trace_gates)
            e_ok, _, _ = py_eval_enl2(*esc)
            b_ok, _, _ = py_eval_enl3(*batch)
            h_ok, _, _, _ = py_eval_enl4(*hygiene)
            a_ok, _ = py_eval_enl5(*act)
            return t_pos and e_ok and b_ok and h_ok and a_ok

        self.assertTrue(eval_unified())
        self.assertTrue(eval_unified(esc=("paired_rfc1918_lan_qwen4", True, True, 4, 0)))
        self.assertFalse(eval_unified(trace_gates=(True, True, True, False, True, True)))
        self.assertFalse(eval_unified(esc=("public_cloud_api", True, True, 4, 0)))
        self.assertFalse(eval_unified(esc=("local_ouro", False, False, 5, 0)))
        self.assertFalse(eval_unified(batch=(15, 40, True)))
        self.assertFalse(eval_unified(batch=(16, 39, True)))
        self.assertFalse(eval_unified(batch=(16, 40, False)))
        self.assertFalse(eval_unified(hygiene=(70, False, True)))
        self.assertFalse(eval_unified(hygiene=(10, False, False)))
        self.assertFalse(eval_unified(act=(True, False, True, True)))


if __name__ == "__main__":
    unittest.main(verbosity=2)
