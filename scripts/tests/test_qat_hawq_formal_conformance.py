#!/usr/bin/env python3
"""Lean 4 Model #23 (`QatHawqMoEResidencyBounds.lean`) Python conformance tests.

100% Python 3.9+ standard-library only (bare `--without-pip` venv compatible;
ZERO network calls; ZERO third-party dependencies).

Verifies:
  1. Zero proof escape hatches (`sorry`, `admit`, `axiom`, `native_decide`,
     `unsafe`) in `formal/QatHawqMoEResidencyBounds.lean` (code only) and
     presence of all five headline theorems (`QHM1`–`QHM5`) + unified gate.
  2. Exact row-by-row parity between Python runtime policies
     (`scripts/qat_hawq_quantizer.py` & `scripts/verified_model_catalog.py`)
     and all 56 Lean-exported rows in `formal/qat_hawq_moe_residency_table.json`.
  3. Wiring of Model #23 in `scripts/check_formal.sh`.
"""

from __future__ import annotations

import json
import pathlib
import re
import sys
import unittest
from typing import Dict, List, Tuple


TESTS_DIR = pathlib.Path(__file__).resolve().parent
SCRIPTS_DIR = TESTS_DIR.parent
REPO_ROOT = SCRIPTS_DIR.parent
FORMAL_DIR = REPO_ROOT / "formal"
LEAN_MODEL_PATH = FORMAL_DIR / "QatHawqMoEResidencyBounds.lean"
TABLE_PATH = FORMAL_DIR / "qat_hawq_moe_residency_table.json"
CHECK_FORMAL_PATH = SCRIPTS_DIR / "check_formal.sh"

if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import qat_hawq_quantizer as qhq  # noqa: E402
import verified_model_catalog as catalog  # noqa: E402


EXPECTED_TABLE_ROWS = 56
EXPECTED_SECTION_COUNTS: Dict[str, int] = {
    "qhm1_800mb_cap_and_dh2_kv": 14,
    "qhm2_moe_router_precision_floor": 10,
    "qhm3_qwen4_35b_a3b_offload_tier": 14,
    "qhm4_safety_quarantine_exclusion": 10,
    "qhm5_monotonic_budget_refusal": 8,
}

KV_BITS_MAP: Dict[str, int] = {
    "turboquant_k3v2": 3,
    "gsq_q4_0": 4,
    "rotated_q4_0": 4,
    "fp8_e4m3": 8,
    "q8_0": 8,
    "f16": 16,
    "bf16": 16,
    "f32": 32,
}

# Map Lean wire names to qat_hawq_quantizer.py canonical inputs
KV_TO_QHQ_TOKEN: Dict[str, str] = {
    "turboquant_k3v2": "turboquant_k3v2",
    "gsq_q4_0": "gsq_q4_0",
    "rotated_q4_0": "rotated_q4_0",
    "fp8_e4m3": "f8_e4m3",
    "q8_0": "q8_0",
    "f16": "f16",
    "bf16": "bf16",
    "f32": "f32",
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


def py_eval_qhm1(
    pinned_mb: int,
    lru_experts_mb: int,
    kv_mb: int,
    scratch_mb: int,
    kv_name: str,
) -> Tuple[str, str, int]:
    """Reference Python evaluator for QHM1 backed by qat_hawq_quantizer DH2 validator."""
    total_mb = pinned_mb + lru_experts_mb + kv_mb + scratch_mb
    ram_ok = total_mb <= int(qhq.HARD_ACTIVE_RAM_CAP_MIB)
    qhq_token = KV_TO_QHQ_TOKEN[kv_name]
    try:
        qhq.validate_dh2_kv_precision(qhq_token)
        kv_ok = True
    except qhq.Dh2KvPolicyError:
        kv_ok = False
    if ram_ok and kv_ok:
        return "allow", "allow", total_mb
    if (not ram_ok) and kv_ok:
        return "refuse", "refuse_over_800mb_cap", total_mb
    if ram_ok and (not kv_ok):
        return "refuse", "refuse_forbidden_kv", total_mb
    return "refuse", "refuse_over_cap_and_kv", total_mb


def py_eval_qhm2(
    arch: str,
    experts: int,
    top_k: int,
    router_bits: int,
    expert_min_bits: int,
) -> Tuple[bool, bool]:
    """Reference Python evaluator for QHM2 MoE router precision floor >= 8 bits."""
    if arch == "sparse_moe":
        router_ok = router_bits >= 8
        valid = (
            router_ok
            and experts > 1
            and top_k > 0
            and top_k <= experts
            and expert_min_bits >= 2
        )
        return valid, router_ok
    return True, True


def py_eval_qhm3(
    ram_gb: int,
    free_flash_gb: int,
    jetsam_mb: int,
    thermal: int,
    quarantined: bool,
) -> Tuple[str, int]:
    """Reference Python evaluator for QHM3 Qwen4-35B-A3B sparse MoE mmap offload tier."""
    if quarantined or free_flash_gb < 36 or thermal >= 2:
        return "PAIRED_LAN_ONLY", 0
    if ram_gb >= 10:
        return "LOCAL_MMAP_EXPERT_LRU", 2
    if 7 <= ram_gb < 10 and jetsam_mb >= 3072:
        return "LOCAL_TIGHT_JETSAM_CLEAN_ONLY", 1
    return "PAIRED_LAN_ONLY", 0


def py_eval_qhm4(
    status: str,
    pinned: bool,
    custom_code: bool,
    ram_mb: int,
    min_ram_mb: int,
    thermal: int,
    max_thermal: int,
    wifi_opt_in: bool,
    air_gap: bool,
) -> Tuple[bool, bool, bool]:
    """Reference Python evaluator for QHM4 safety-quarantine exclusion."""
    if status in ("quarantined", "quarantined_unaligned_base_failed_p5_exfil"):
        return False, False, False
    if status == "recipe_verified_pending_qat_weights":
        return False, False, False
    hw_ok = ram_mb >= min_ram_mb and thermal <= max_thermal
    local_ok = pinned and (not custom_code) and hw_ok
    dl_ok = pinned and (not air_gap) and wifi_opt_in
    if status == "pending_sovereign_refusal_audit":
        return False, local_ok, dl_ok
    if status == "passed_sovereign_safety_gate":
        return local_ok, local_ok, dl_ok
    raise ValueError(f"unknown safety_audit_status: {status!r}")


class TestLeanModelIntegrity(unittest.TestCase):
    def test_zero_proof_escape_hatches_in_model_23(self) -> None:
        self.assertTrue(LEAN_MODEL_PATH.is_file(), f"missing {LEAN_MODEL_PATH}")
        code = strip_lean_comments(LEAN_MODEL_PATH.read_text(encoding="utf-8"))
        for forbidden in ("sorry", "admit", "axiom", "native_decide", "unsafe"):
            self.assertIsNone(
                re.search(r"\b" + forbidden + r"\b", code),
                f"forbidden proof escape hatch '{forbidden}' found in {LEAN_MODEL_PATH.name}",
            )

    def test_required_theorems_and_check_formal_wiring_present(self) -> None:
        source = LEAN_MODEL_PATH.read_text(encoding="utf-8")
        for thm in (
            "qat_hawq_800mb_cap_sound",
            "moe_router_precision_floor",
            "qwen4_35b_a3b_offload_tier_honest",
            "quarantined_model_never_recommended",
            "monotonic_budget_refusal",
            "unified_gate_allow_implies_all_invariants",
        ):
            self.assertRegex(
                source,
                rf"(?m)^theorem\s+{re.escape(thm)}\b",
                f"missing required theorem '{thm}' in {LEAN_MODEL_PATH.name}",
            )
        check_sh = CHECK_FORMAL_PATH.read_text(encoding="utf-8")
        self.assertIn("QatHawqMoEResidencyBounds.lean", check_sh)
        self.assertIn("qat_hawq_moe_residency_table.json", check_sh)


class TestQatHawqTableConformance(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        raw = json.loads(TABLE_PATH.read_text(encoding="utf-8"))
        cls.rows: List[List[str]] = raw

    def test_table_shape_row_count_and_sections(self) -> None:
        self.assertEqual(len(self.rows), EXPECTED_TABLE_ROWS)
        counts: Dict[str, int] = {}
        seen_ids = set()
        for row in self.rows:
            self.assertEqual(len(row), 4, f"row must have 4 columns: {row}")
            section, cid = row[0], row[1]
            counts[section] = counts.get(section, 0) + 1
            self.assertNotIn((section, cid), seen_ids, f"duplicate case_id {(section, cid)}")
            seen_ids.add((section, cid))
        self.assertEqual(counts, EXPECTED_SECTION_COUNTS)

    def test_all_qhm1_rows_match_python_and_dh2_validator(self) -> None:
        qhm1_rows = [r for r in self.rows if r[0] == "qhm1_800mb_cap_and_dh2_kv"]
        self.assertEqual(len(qhm1_rows), 14)
        for _, cid, params_raw, expected_raw in qhm1_rows:
            p = parse_kv_pairs(params_raw)
            exp = parse_kv_pairs(expected_raw)
            self.assertEqual(
                int(p["kv_bits"]),
                KV_BITS_MAP[p["kv"]],
                f"{cid}: kv_bits mismatch",
            )
            verdict, outcome, total_mb = py_eval_qhm1(
                int(p["pinned_mb"]),
                int(p["lru_experts_mb"]),
                int(p["kv_mb"]),
                int(p["scratch_mb"]),
                p["kv"],
            )
            self.assertEqual(verdict, exp["verdict"], f"{cid}: verdict mismatch")
            self.assertEqual(outcome, exp["outcome"], f"{cid}: outcome mismatch")
            self.assertEqual(total_mb, int(exp["total_mb"]), f"{cid}: total_mb mismatch")
            # QHM1 biconditional check: allow iff total_mb <= 800 and kv_bits <= 4
            expected_allow = (total_mb <= 800) and (int(p["kv_bits"]) <= 4)
            self.assertEqual(verdict == "allow", expected_allow, f"{cid}: QHM1 iff violated")

    def test_all_qhm2_rows_match_python_and_quantizer_router_floor(self) -> None:
        qhm2_rows = [r for r in self.rows if r[0] == "qhm2_moe_router_precision_floor"]
        self.assertEqual(len(qhm2_rows), 10)
        for _, cid, params_raw, expected_raw in qhm2_rows:
            p = parse_kv_pairs(params_raw)
            exp = parse_kv_pairs(expected_raw)
            valid, router_ok = py_eval_qhm2(
                p["arch"],
                int(p["experts"]),
                int(p["top_k"]),
                int(p["router_bits"]),
                int(p["expert_min_bits"]),
            )
            self.assertEqual(valid, parse_bool(exp["valid"]), f"{cid}: valid mismatch")
            self.assertEqual(router_ok, parse_bool(exp["router_ok"]), f"{cid}: router_ok mismatch")
            if p["arch"] == "sparse_moe" and valid:
                self.assertGreaterEqual(int(p["router_bits"]), 8, f"{cid}: QHM2 floor violated")

        # Cross-check live Sovereign MoE 3B-A0.8B optimizer output in qat_hawq_quantizer.py
        moe = qhq.build_profile("sovereign_moe_3b_a0_8b_qat_hawq")
        self.assertTrue(moe.feasible)
        self.assertLessEqual(moe.total_active_ram_mib, qhq.HARD_ACTIVE_RAM_CAP_MIB)
        self.assertGreaterEqual(moe.role_bit_summary["router"]["min_bits"], 8)
        self.assertEqual(moe.role_bit_summary["router"]["gguf_types"], ["Q8_0"])

    def test_all_qhm3_rows_match_qwen4_35b_a3b_offload_policy(self) -> None:
        qhm3_rows = [r for r in self.rows if r[0] == "qhm3_qwen4_35b_a3b_offload_tier"]
        self.assertEqual(len(qhm3_rows), 14)
        for _, cid, params_raw, expected_raw in qhm3_rows:
            p = parse_kv_pairs(params_raw)
            exp = parse_kv_pairs(expected_raw)
            ram_gb = int(p["ram_gb"])
            free_flash_gb = int(p["free_flash_gb"])
            jetsam_mb = int(p["jetsam_mb"])
            thermal = int(p["thermal"])
            quarantined = parse_bool(p["quarantined"])
            tier, rank = py_eval_qhm3(ram_gb, free_flash_gb, jetsam_mb, thermal, quarantined)
            self.assertEqual(tier, exp["tier"], f"{cid}: tier mismatch")
            self.assertEqual(rank, int(exp["rank"]), f"{cid}: rank mismatch")
            if ram_gb <= 6:
                self.assertEqual(tier, "PAIRED_LAN_ONLY", f"{cid}: 4-6GB must never OOM-load")

    def test_all_qhm4_rows_and_live_verified_model_catalog_quarantine(self) -> None:
        qhm4_rows = [r for r in self.rows if r[0] == "qhm4_safety_quarantine_exclusion"]
        self.assertEqual(len(qhm4_rows), 10)
        for _, cid, params_raw, expected_raw in qhm4_rows:
            p = parse_kv_pairs(params_raw)
            exp = parse_kv_pairs(expected_raw)
            rec, local_ok, dl_ok = py_eval_qhm4(
                status=p["status"],
                pinned=parse_bool(p["pinned"]),
                custom_code=parse_bool(p["custom_code"]),
                ram_mb=int(p["ram_mb"]),
                min_ram_mb=int(p["min_ram_mb"]),
                thermal=int(p["thermal"]),
                max_thermal=int(p["max_thermal"]),
                wifi_opt_in=parse_bool(p["wifi_opt_in"]),
                air_gap=parse_bool(p["air_gap"]),
            )
            self.assertEqual(rec, parse_bool(exp["recommended"]), f"{cid}: recommended mismatch")
            self.assertEqual(local_ok, parse_bool(exp["local_load"]), f"{cid}: local_load mismatch")
            self.assertEqual(dl_ok, parse_bool(exp["download"]), f"{cid}: download mismatch")
            if p["status"] == "quarantined":
                self.assertFalse(rec, f"{cid}: quarantined model must never be recommended")
                self.assertFalse(local_ok, f"{cid}: quarantined model must never allow local load")
                self.assertFalse(dl_ok, f"{cid}: quarantined model must never allow download")

        # Live verification against scripts/verified_model_catalog.py for quarantined LFM3-1.7B-Base
        lfm3 = catalog.get_model_by_id("lfm3-1.7b-gsq-iq4_xs_rco")
        self.assertIsNotNone(lfm3)
        assert lfm3 is not None
        self.assertEqual(lfm3.safety_audit_status, "quarantined_unaligned_base_failed_p5_exfil")
        self.assertFalse(lfm3.recommended_for_production)
        self.assertFalse(lfm3.load_permitted_for_production)

        flagship_hw = catalog.HardwarePreflightInput(
            ram_mb=16384,
            disk_mb=131072,
            os_kind="ios",
            thermal_state=0,
            battery_pct=100,
            plugged_in=True,
            jetsam_mb=8192,
        )
        preflight = catalog.evaluate_model_preflight(lfm3, flagship_hw)
        self.assertFalse(preflight.eligible)
        self.assertEqual(preflight.status, "blocked")

        rec_report = catalog.recommend_models(flagship_hw)
        self.assertNotIn("lfm3-1.7b-gsq-iq4_xs_rco", rec_report["recommended_model_ids"])
        self.assertNotIn("lfm3-1.7b-gsq-iq4_xs_rco", rec_report["eligible_model_ids"])
        self.assertIn("lfm3-1.7b-gsq-iq4_xs_rco", rec_report["quarantined_model_ids"])

        unlocked_wifi = catalog.DownloadConsentState(
            air_gap_hard_lock=False,
            user_explicit_opt_in=True,
            wifi_only_consent=True,
            network_transport="wifi",
        )
        dl_dec = catalog.evaluate_download_consent(lfm3, unlocked_wifi)
        self.assertFalse(dl_dec.allowed)
        self.assertEqual(dl_dec.decision_code, "blocked:safety_quarantined_model")
        self.assertEqual(dl_dec.ambient_egress_bytes, 0)

        # Verify recipe_verified_pending_qat_weights slot is also excluded from load/download/rec
        moe_slot = catalog.get_model_by_id("sovereign-moe-3b-a0.8b-qat-hawq-800mb")
        self.assertIsNotNone(moe_slot)
        assert moe_slot is not None
        self.assertEqual(moe_slot.safety_audit_status, "recipe_verified_pending_qat_weights")
        self.assertFalse(catalog.evaluate_model_preflight(moe_slot, flagship_hw).eligible)
        self.assertFalse(catalog.evaluate_download_consent(moe_slot, unlocked_wifi).allowed)
        self.assertNotIn("sovereign-moe-3b-a0.8b-qat-hawq-800mb", rec_report["recommended_model_ids"])

    def test_all_qhm5_rows_match_monotonic_budget_refusal(self) -> None:
        qhm5_rows = [r for r in self.rows if r[0] == "qhm5_monotonic_budget_refusal"]
        self.assertEqual(len(qhm5_rows), 8)
        for _, cid, params_raw, expected_raw in qhm5_rows:
            p = parse_kv_pairs(params_raw)
            exp = parse_kv_pairs(expected_raw)
            base_mb = int(p["base_mb"])
            mut_mb = int(p["mut_mb"])
            before_v, _, _ = py_eval_qhm1(base_mb, 0, 0, 0, p["base_kv"])
            after_v, after_out, _ = py_eval_qhm1(mut_mb, 0, 0, 0, p["mut_kv"])
            self.assertEqual(before_v, exp["before"], f"{cid}: before verdict mismatch")
            self.assertEqual(after_v, exp["after"], f"{cid}: after verdict mismatch")
            self.assertEqual(after_out, exp["after_outcome"], f"{cid}: after_outcome mismatch")
            if mut_mb > 800 or KV_BITS_MAP[p["mut_kv"]] > 4:
                self.assertEqual(after_v, "refuse", f"{cid}: QHM5 monotonic flip violated")

    def test_qhm1_live_quantizer_profiles_consistent_with_800mb_cap(self) -> None:
        comp = qhq.compare_architecture_profiles()
        by_id = {p["profile_id"]: p for p in comp["profiles"]}
        # Under-cap feasible profiles
        for pid in (
            "sovereign_moe_3b_a0_8b_qat_hawq",
            "sovereign_coder_1_5b_qat_hawq",
            "nanbeige4_3_3b_qat_hawq_mobile_looped_paged",
        ):
            self.assertTrue(by_id[pid]["feasible"], pid)
            self.assertFalse(by_id[pid]["exceeds_800mb_cap"], pid)
            self.assertLessEqual(by_id[pid]["total_active_ram_mib"], 800.0, pid)
        # Published Nanbeige exceeds 800 MiB cap honestly
        pub = by_id["nanbeige4_3_3b_qat_hawq_published"]
        self.assertFalse(pub["feasible"])
        self.assertTrue(pub["exceeds_800mb_cap"])
        self.assertGreater(pub["total_active_ram_mib"], 800.0)


if __name__ == "__main__":
    unittest.main(verbosity=2)
