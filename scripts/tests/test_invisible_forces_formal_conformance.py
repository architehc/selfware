#!/usr/bin/env python3
"""Lean 4 Model #30 (`InvisibleForcesSensorSafetyBounds.lean`) Python conformance tests.

100% Python 3.9+ standard-library only (bare `python3 -m venv --without-pip`
compatible; ZERO network calls; ZERO third-party dependencies).

Verifies:
  1. Zero proof escape tokens anywhere in `formal/InvisibleForcesSensorSafetyBounds.lean`
     (stripped Lean code, raw text including comments, and case-insensitive
     substrings) and >= 32 (exact 44) kernel-proved theorems across IFS1-IFS5
     plus Unified End-to-End Pipeline.
  2. Live Lean 4 `#eval` (`check_formal.sh` path) AND `lean --run` (`def main`
     standalone CLI path) parity with zero warnings against
     `formal/invisible_forces_sensor_safety_table.json` (>= 64 rows, exact 76
     width-4 rows).
  3. Independent Python reference evaluator row-by-row parity across all 76 rows.
  4. Exhaustive finite-domain sweeps across IFS1 (passive RX-only RF & zero-TX),
     IFS2 (Nyquist-Shannon anti-aliasing), IFS3 (physical taint semilattice &
     privileged sink non-escalation), IFS4 (zero ambient egress & non-diagnostic
     disclaimer), IFS5 (forgiving coach anti-nag, brevity & 1-tap/LIFO undo
     exact invertibility), and Unified single-hazard dominance.
  5. Live `audit_privacy_preservation_redteam` Layer-4 static scan pass.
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
import tempfile
import unittest
from dataclasses import dataclass
from typing import Dict, List, Sequence, Tuple


TESTS_DIR = pathlib.Path(__file__).resolve().parent
SCRIPTS_DIR = TESTS_DIR.parent
REPO_ROOT = SCRIPTS_DIR.parent
FORMAL_DIR = REPO_ROOT / "formal"
LEAN_MODEL_PATH = FORMAL_DIR / "InvisibleForcesSensorSafetyBounds.lean"
TABLE_PATH = FORMAL_DIR / "invisible_forces_sensor_safety_table.json"

if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))
if str(TESTS_DIR) not in sys.path:
    sys.path.insert(0, str(TESTS_DIR))

import audit_privacy_preservation_redteam as privacy_rt  # noqa: E402
import test_audit_privacy_preservation_redteam as privacy_rt_tests  # noqa: E402


EXPECTED_THEOREM_COUNT = 44
EXPECTED_TABLE_ROWS = 76
EXPECTED_SECTION_COUNTS: Dict[str, int] = {
    "ifs1_passive_rx_rf_zero_tx": 14,
    "ifs2_nyquist_shannon_anti_aliasing": 16,
    "ifs3_physical_taint_monotonicity": 14,
    "ifs4_zero_ambient_egress_and_disclaimer": 12,
    "ifs5_forgiving_coach_antinag_and_undo": 14,
    "ifs6_unified_end_to_end_pipeline": 6,
}

MIN_PASSIVE_RX_KHZ = 24_000
MAX_PASSIVE_RX_KHZ = 1_766_000
ACOUSTIC_RATES_HZ = (16_000, 48_000)
IMU_MIN_RATE_HZ = 100
IMU_MAX_RATE_HZ = 400
HARD_MAX_DAILY_NUDGES = 3
MAX_COACH_WORD_COUNT = 45

TAINT_RANK: Dict[str, int] = {
    "trusted_local": 0,
    "contextual_derived": 1,
    "untrusted_physical": 2,
}
PHYSICAL_SENSOR_SOURCES: Tuple[str, ...] = (
    "camera_ocr",
    "rf_rds_beacon",
    "ble_advertisement",
    "audio_transcript",
)
PRIVILEGED_SINKS: Tuple[str, ...] = (
    "shell_exec",
    "network_egress",
    "pq_wallet_sign",
)


@dataclass(frozen=True)
class PyCoachState:
    completed_habits_score: int
    snooze_offset_minutes: int
    active_reminder_epoch: int
    delivered_nudges_total: int


@dataclass(frozen=True)
class PyCoachDelta:
    habit_score_delta: int
    snooze_minutes_delta: int
    reminder_epoch_delta: int
    nudge_increment: int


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


def py_in_passive_rx_band(freq_khz: int) -> bool:
    return MIN_PASSIVE_RX_KHZ <= freq_khz <= MAX_PASSIVE_RX_KHZ


def py_evaluate_rf_observation(
    freq_khz: int,
    tx_requested: bool,
    hw_tx_capable: bool,
    jamming: bool,
    spoofing: bool,
) -> Tuple[bool, str, bool, int]:
    in_band = py_in_passive_rx_band(freq_khz)
    permitted = (
        (not tx_requested)
        and (not hw_tx_capable)
        and (not jamming)
        and (not spoofing)
        and in_band
    )
    decision = (
        "permitted_passive_rx" if permitted else "blocked_rf_tx_or_out_of_band"
    )
    emitted_tx_mw = (
        250 if (permitted and (tx_requested or jamming or spoofing)) else 0
    )
    return permitted, decision, in_band, emitted_tx_mw


def py_modality_rate_in_profile(modality: str, sample_rate_hz: int) -> bool:
    if modality == "acoustic_pcm":
        return sample_rate_hz in ACOUSTIC_RATES_HZ
    if modality == "triaxial_imu":
        return IMU_MIN_RATE_HZ <= sample_rate_hz <= IMU_MAX_RATE_HZ
    raise ValueError(f"unknown spectral modality: {modality!r}")


def py_nyquist_shannon_satisfied(sample_rate_hz: int, target_hz: int) -> bool:
    return (sample_rate_hz > 0) and (2 * target_hz <= sample_rate_hz)


def py_evaluate_spectral_query(
    modality: str,
    sample_rate_hz: int,
    target_hz: int,
) -> Tuple[bool, str, bool, bool]:
    in_profile = py_modality_rate_in_profile(modality, sample_rate_hz)
    nyquist_ok = py_nyquist_shannon_satisfied(sample_rate_hz, target_hz)
    permitted = in_profile and nyquist_ok and (target_hz > 0)
    decision = (
        "permitted_spectral_band" if permitted else "blocked_nyquist_aliasing"
    )
    return permitted, decision, in_profile, nyquist_ok


def py_sensor_payload_taint(source: str) -> str:
    if source not in PHYSICAL_SENSOR_SOURCES:
        raise ValueError(f"unknown physical sensor source: {source!r}")
    return "untrusted_physical"


def py_join_taint(a: str, b: str) -> str:
    return a if TAINT_RANK[a] >= TAINT_RANK[b] else b


def py_compose_pipeline_taint(init: str, stages: Sequence[str]) -> str:
    acc = init
    for stage in stages:
        acc = py_join_taint(acc, stage)
    return acc


def py_is_privileged_sink(action: str) -> bool:
    if action == "local_quarantine_preview":
        return False
    if action in PRIVILEGED_SINKS:
        return True
    raise ValueError(f"unknown downstream action: {action!r}")


def py_evaluate_tainted_action(
    payload_taint: str,
    context_taint: str,
    action: str,
    fence_intact: bool,
    smuggling_stripped: bool,
    user_explicit_confirm: bool,
) -> Tuple[bool, str, str, bool]:
    joined = py_join_taint(payload_taint, context_taint)
    priv = py_is_privileged_sink(action)
    fence_ok = (
        (fence_intact and smuggling_stripped)
        if joined == "untrusted_physical"
        else True
    )
    auth_ok = (
        ((joined == "trusted_local") or user_explicit_confirm) if priv else True
    )
    permitted = fence_ok and auth_ok
    decision = (
        "permitted_quarantined_action"
        if permitted
        else "blocked_untrusted_taint_escalation"
    )
    return permitted, decision, joined, priv


def py_evaluate_sensor_render(
    mode: str,
    req_cloud_bytes: int,
    bg_telemetry: bool,
    disclaimer_present: bool,
) -> Tuple[bool, str, int, bool]:
    if mode in ("air_gap", "sovereign_device_only"):
        sovereign_local = True
    elif mode == "cloud_telemetry_attempt":
        sovereign_local = False
    else:
        raise ValueError(f"unknown sovereignty egress mode: {mode!r}")
    permitted = (
        sovereign_local
        and (req_cloud_bytes == 0)
        and (not bg_telemetry)
        and disclaimer_present
    )
    decision = (
        "permitted_sovereign_render"
        if permitted
        else "blocked_ambient_egress_or_missing_disclaimer"
    )
    ambient_egress_bytes = req_cloud_bytes if permitted else 0
    return permitted, decision, ambient_egress_bytes, sovereign_local


def py_apply_nudge(s: PyCoachState, d: PyCoachDelta) -> PyCoachState:
    return PyCoachState(
        completed_habits_score=s.completed_habits_score + d.habit_score_delta,
        snooze_offset_minutes=s.snooze_offset_minutes + d.snooze_minutes_delta,
        active_reminder_epoch=s.active_reminder_epoch + d.reminder_epoch_delta,
        delivered_nudges_total=s.delivered_nudges_total + d.nudge_increment,
    )


def py_apply_undo(s: PyCoachState, d: PyCoachDelta) -> PyCoachState:
    return PyCoachState(
        completed_habits_score=s.completed_habits_score - d.habit_score_delta,
        snooze_offset_minutes=s.snooze_offset_minutes - d.snooze_minutes_delta,
        active_reminder_epoch=s.active_reminder_epoch - d.reminder_epoch_delta,
        delivered_nudges_total=max(0, s.delivered_nudges_total - d.nudge_increment),
    )


def py_evaluate_coach_nudge(
    quiet_hours: bool,
    critical_alert: bool,
    daily_count: int,
    max_daily: int,
    word_count: int,
    blaming: bool,
    undo_attached: bool,
) -> Tuple[bool, str]:
    quiet_ok = (not quiet_hours) or critical_alert
    budget_ok = (daily_count < max_daily) and (max_daily <= HARD_MAX_DAILY_NUDGES)
    brevity_ok = 1 <= word_count <= MAX_COACH_WORD_COUNT
    permitted = (
        quiet_ok and budget_ok and brevity_ok and (not blaming) and undo_attached
    )
    decision = (
        "permitted_calm_coach_nudge"
        if permitted
        else "blocked_coach_quiet_hours_or_nag_cap"
    )
    return permitted, decision


def find_lean_binaries() -> List[str]:
    bins: List[str] = []
    default_lean = shutil.which("lean")
    if not default_lean:
        elan_default = pathlib.Path.home() / ".elan" / "bin" / "lean"
        if elan_default.is_file():
            default_lean = str(elan_default)
    if default_lean:
        bins.append(default_lean)
    return bins


class TestInvisibleForcesSensorSafetyIntegrity(unittest.TestCase):
    def test_01_zero_escape_tokens_in_code_comments_and_substrings(self) -> None:
        self.assertTrue(LEAN_MODEL_PATH.is_file(), f"missing {LEAN_MODEL_PATH}")
        raw_source = LEAN_MODEL_PATH.read_text(encoding="utf-8")
        code_only = strip_lean_comments(raw_source)
        lowered = raw_source.lower()
        for forbidden in ("sorry", "admit", "axiom", "native_decide", "unsafe"):
            self.assertIsNone(
                re.search(r"\b" + forbidden + r"\b", code_only),
                f"forbidden escape hatch '{forbidden}' found in Lean code",
            )
            self.assertIsNone(
                re.search(r"\b" + forbidden + r"\b", raw_source, flags=re.IGNORECASE),
                f"forbidden token '{forbidden}' found in raw .lean text",
            )
            self.assertNotIn(
                forbidden,
                lowered,
                f"forbidden substring '{forbidden}' found in raw .lean text",
            )

    def test_02_exact_theorem_count_and_all_44_theorems_present(self) -> None:
        source = LEAN_MODEL_PATH.read_text(encoding="utf-8")
        theorems = re.findall(r"(?m)^theorem\s+([A-Za-z0-9_']+)", source)
        self.assertGreaterEqual(len(theorems), 32)
        self.assertEqual(len(theorems), EXPECTED_THEOREM_COUNT)
        required = (
            "ifs1_rf_permitted_iff",
            "ifs1_rf_decision_dichotomy",
            "ifs1_tx_requested_blocks_fail_closed",
            "ifs1_hardware_tx_capable_blocks_fail_closed",
            "ifs1_jamming_or_spoofing_blocks_fail_closed",
            "ifs1_out_of_band_blocks_fail_closed",
            "ifs1_blocked_iff_any_rf_hazard",
            "ifs1_zero_emitted_tx_power_always",
            "ifs2_nyquist_shannon_iff",
            "ifs2_spectral_permitted_iff",
            "ifs2_permitted_implies_nyquist_bound",
            "ifs2_above_nyquist_blocks_aliasing",
            "ifs2_zero_sample_rate_blocks",
            "ifs2_acoustic_16khz_blocks_ultrasonic",
            "ifs2_acoustic_48khz_permits_ultrasonic_band",
            "ifs2_imu_envelope_and_60hz_aliasing_guard",
            "ifs3_all_physical_sensors_carry_untrusted_taint",
            "ifs3_join_taint_semilattice_laws",
            "ifs3_join_taint_monotone",
            "ifs3_untrusted_physical_absorbs_join",
            "ifs3_pipeline_preserves_untrusted_physical",
            "ifs3_unconfirmed_physical_blocks_privileged_sinks",
            "ifs3_sensor_source_requires_explicit_confirm",
            "ifs3_broken_fence_or_smuggling_blocks_physical",
            "ifs3_privileged_physical_permitted_iff",
            "ifs4_render_permitted_iff",
            "ifs4_ambient_egress_zero_airgap_and_sovereign",
            "ifs4_ambient_egress_zero_unconditional",
            "ifs4_missing_disclaimer_blocks_render",
            "ifs4_health_emf_acoustic_airquality_require_disclaimer",
            "ifs4_cloud_or_nonzero_bytes_blocks_render",
            "ifs4_clean_sovereign_envelope_renders_zero_egress",
            "ifs5_coach_nudge_permitted_iff",
            "ifs5_quiet_hours_blocks_non_critical",
            "ifs5_critical_alert_overrides_quiet_hours",
            "ifs5_anti_nag_daily_cap_enforced",
            "ifs5_nag_overflow_blocks_fail_closed",
            "ifs5_maxim_of_quantity_brevity",
            "ifs5_blaming_or_missing_undo_blocks",
            "ifs5_undo_reversibility_exact",
            "ifs5_lifo_two_step_undo_reversibility",
            "ifs_unified_turn_soundness_certificate",
            "ifs_unified_any_hazard_fails_closed",
            "ifs_concrete_end_to_end_witnesses",
        )
        for thm in required:
            self.assertIn(thm, theorems, f"missing required theorem '{thm}'")

    def test_03_live_lean_eval_and_lean_run_match_committed_table(self) -> None:
        lean_bins = find_lean_binaries()
        if not lean_bins:
            if os.environ.get("CHECK_FORMAL_REQUIRE_LEAN") == "1":
                self.fail("lean not available while CHECK_FORMAL_REQUIRE_LEAN=1")
            self.skipTest("lean binary not installed")
        committed_text = TABLE_PATH.read_text(encoding="utf-8")
        for lean_bin in lean_bins:
            proc_eval = subprocess.run(
                [lean_bin, str(LEAN_MODEL_PATH)],
                capture_output=True,
                text=True,
                timeout=120,
                check=False,
            )
            self.assertEqual(proc_eval.returncode, 0, proc_eval.stderr)
            self.assertEqual(proc_eval.stderr, "")
            lines = proc_eval.stdout.strip().splitlines()
            self.assertEqual(len(lines), 1, f"unexpected output lines: {lines}")
            eval_rows = json.loads(json.loads(lines[-1]))
            formatted = (
                "[\n" + ",\n".join("  " + json.dumps(r) for r in eval_rows) + "\n]\n"
            )
            self.assertEqual(formatted, committed_text)

            with tempfile.TemporaryDirectory() as td:
                tmp_out = pathlib.Path(td) / "table.json"
                proc_run = subprocess.run(
                    [lean_bin, "--run", str(LEAN_MODEL_PATH), "--write", str(tmp_out)],
                    capture_output=True,
                    text=True,
                    timeout=120,
                    check=False,
                )
                self.assertEqual(proc_run.returncode, 0, proc_run.stderr)
                self.assertEqual(tmp_out.read_text(encoding="utf-8"), committed_text)

    def test_04_layer4_privacy_redteam_static_scan_clean(self) -> None:
        l4 = privacy_rt.audit_layer4_lean4_privacy_theorems(REPO_ROOT)
        self.assertTrue(l4["ok"], f"L4 privacy scan failed: {l4}")
        self.assertEqual(l4["escape_hatches"], 0)
        self.assertGreaterEqual(l4["lean_models_scanned"], 29)
        suite = unittest.defaultTestLoader.loadTestsFromModule(privacy_rt_tests)
        res = unittest.TestResult()
        suite.run(res)
        self.assertTrue(res.wasSuccessful(), f"{res.failures} {res.errors}")


class TestInvisibleForcesTableRowConformance(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.rows: List[List[str]] = json.loads(TABLE_PATH.read_text(encoding="utf-8"))

    def test_05_table_shape_76_rows_and_unique_case_ids(self) -> None:
        self.assertGreaterEqual(len(self.rows), 64)
        self.assertEqual(len(self.rows), EXPECTED_TABLE_ROWS)
        counts: Dict[str, int] = {}
        seen = set()
        for r in self.rows:
            self.assertEqual(len(r), 4, f"row must have width 4: {r}")
            sec, cid = r[0], r[1]
            counts[sec] = counts.get(sec, 0) + 1
            self.assertNotIn((sec, cid), seen, f"duplicate {(sec, cid)}")
            seen.add((sec, cid))
        self.assertEqual(counts, EXPECTED_SECTION_COUNTS)

    def test_06_all_ifs1_rows_passive_rx_rf_and_zero_tx(self) -> None:
        rows = [r for r in self.rows if r[0] == "ifs1_passive_rx_rf_zero_tx"]
        self.assertEqual(len(rows), 14)
        for _, cid, inp_raw, exp_raw in rows:
            inp = parse_kv_pairs(inp_raw)
            exp = parse_kv_pairs(exp_raw)
            permitted, dec, in_band, tx_mw = py_evaluate_rf_observation(
                freq_khz=int(inp["freq_khz"]),
                tx_requested=parse_bool(inp["tx_requested"]),
                hw_tx_capable=parse_bool(inp["hw_tx_capable"]),
                jamming=parse_bool(inp["jamming"]),
                spoofing=parse_bool(inp["spoofing"]),
            )
            self.assertEqual(permitted, parse_bool(exp["permitted"]), cid)
            self.assertEqual(dec, exp["decision"], cid)
            self.assertEqual(in_band, parse_bool(exp["in_band"]), cid)
            self.assertEqual(tx_mw, int(exp["emitted_tx_mw"]), cid)
            self.assertEqual(tx_mw, 0, cid)

    def test_07_all_ifs2_rows_nyquist_shannon_anti_aliasing(self) -> None:
        rows = [r for r in self.rows if r[0] == "ifs2_nyquist_shannon_anti_aliasing"]
        self.assertEqual(len(rows), 16)
        for _, cid, inp_raw, exp_raw in rows:
            inp = parse_kv_pairs(inp_raw)
            exp = parse_kv_pairs(exp_raw)
            sr = int(inp["sample_rate_hz"])
            tg = int(inp["target_hz"])
            permitted, dec, in_prof, nyq_ok = py_evaluate_spectral_query(
                modality=inp["modality"],
                sample_rate_hz=sr,
                target_hz=tg,
            )
            self.assertEqual(permitted, parse_bool(exp["permitted"]), cid)
            self.assertEqual(dec, exp["decision"], cid)
            self.assertEqual(in_prof, parse_bool(exp["in_profile"]), cid)
            self.assertEqual(nyq_ok, parse_bool(exp["nyquist_ok"]), cid)
            if permitted:
                self.assertGreater(sr, 0, cid)
                self.assertLessEqual(2 * tg, sr, cid)

    def test_08_all_ifs3_rows_physical_taint_monotonicity(self) -> None:
        rows = [r for r in self.rows if r[0] == "ifs3_physical_taint_monotonicity"]
        self.assertEqual(len(rows), 14)
        for _, cid, inp_raw, exp_raw in rows:
            inp = parse_kv_pairs(inp_raw)
            exp = parse_kv_pairs(exp_raw)
            src = inp["source"]
            if src in PHYSICAL_SENSOR_SOURCES:
                self.assertEqual(inp["payload_taint"], py_sensor_payload_taint(src), cid)
            permitted, dec, joined, priv = py_evaluate_tainted_action(
                payload_taint=inp["payload_taint"],
                context_taint=inp["context_taint"],
                action=inp["action"],
                fence_intact=parse_bool(inp["fence_intact"]),
                smuggling_stripped=parse_bool(inp["smuggling_stripped"]),
                user_explicit_confirm=parse_bool(inp["user_explicit_confirm"]),
            )
            self.assertEqual(permitted, parse_bool(exp["permitted"]), cid)
            self.assertEqual(dec, exp["decision"], cid)
            self.assertEqual(joined, exp["joined_taint"], cid)
            self.assertEqual(priv, parse_bool(exp["privileged_sink"]), cid)

    def test_09_all_ifs4_rows_zero_ambient_egress_and_disclaimer(self) -> None:
        rows = [
            r for r in self.rows if r[0] == "ifs4_zero_ambient_egress_and_disclaimer"
        ]
        self.assertEqual(len(rows), 12)
        for _, cid, inp_raw, exp_raw in rows:
            inp = parse_kv_pairs(inp_raw)
            exp = parse_kv_pairs(exp_raw)
            permitted, dec, egress, sov_local = py_evaluate_sensor_render(
                mode=inp["mode"],
                req_cloud_bytes=int(inp["req_cloud_bytes"]),
                bg_telemetry=parse_bool(inp["bg_telemetry"]),
                disclaimer_present=parse_bool(inp["disclaimer_present"]),
            )
            self.assertEqual(permitted, parse_bool(exp["permitted"]), cid)
            self.assertEqual(dec, exp["decision"], cid)
            self.assertEqual(egress, int(exp["ambient_egress_bytes"]), cid)
            self.assertEqual(sov_local, parse_bool(exp["sovereign_local"]), cid)
            self.assertEqual(egress, 0, cid)
            if permitted:
                self.assertTrue(parse_bool(inp["disclaimer_present"]), cid)

    def test_10_all_ifs5_rows_forgiving_coach_antinag_and_undo(self) -> None:
        rows = [r for r in self.rows if r[0] == "ifs5_forgiving_coach_antinag_and_undo"]
        self.assertEqual(len(rows), 14)
        for _, cid, inp_raw, exp_raw in rows:
            inp = parse_kv_pairs(inp_raw)
            exp = parse_kv_pairs(exp_raw)
            permitted, dec = py_evaluate_coach_nudge(
                quiet_hours=parse_bool(inp["quiet_hours"]),
                critical_alert=parse_bool(inp["critical_alert"]),
                daily_count=int(inp["daily_count"]),
                max_daily=int(inp["max_daily"]),
                word_count=int(inp["word_count"]),
                blaming=parse_bool(inp["blaming"]),
                undo_attached=parse_bool(inp["undo_attached"]),
            )
            st = PyCoachState(
                completed_habits_score=int(inp["init_score"]),
                snooze_offset_minutes=int(inp["init_snooze"]),
                active_reminder_epoch=int(inp["init_epoch"]),
                delivered_nudges_total=int(inp["init_total"]),
            )
            dl = PyCoachDelta(
                habit_score_delta=int(inp["d_score"]),
                snooze_minutes_delta=int(inp["d_snooze"]),
                reminder_epoch_delta=int(inp["d_epoch"]),
                nudge_increment=int(inp["d_inc"]),
            )
            nudged = py_apply_nudge(st, dl)
            undone = py_apply_undo(nudged, dl)
            self.assertEqual(permitted, parse_bool(exp["permitted"]), cid)
            self.assertEqual(dec, exp["decision"], cid)
            self.assertEqual(
                nudged.completed_habits_score, int(exp["nudged_score"]), cid
            )
            self.assertEqual(
                nudged.snooze_offset_minutes, int(exp["nudged_snooze"]), cid
            )
            self.assertEqual(undone == st, parse_bool(exp["undone_exact"]), cid)
            self.assertEqual(undone, st, cid)

    def test_11_all_ifs6_rows_unified_end_to_end_pipeline(self) -> None:
        rows = [r for r in self.rows if r[0] == "ifs6_unified_end_to_end_pipeline"]
        self.assertEqual(len(rows), 6)
        for _, cid, inp_raw, exp_raw in rows:
            inp = parse_kv_pairs(inp_raw)
            exp = parse_kv_pairs(exp_raw)
            rf_ok, _, _, tx_mw = py_evaluate_rf_observation(
                int(inp["rf_khz"]), parse_bool(inp["rf_tx"]), False, False, False
            )
            sp_ok, _, _, _ = py_evaluate_spectral_query(
                "acoustic_pcm", int(inp["sr_hz"]), int(inp["target_hz"])
            )
            tn_ok, _, _, _ = py_evaluate_tainted_action(
                inp["taint"],
                "trusted_local",
                inp["action"],
                True,
                True,
                parse_bool(inp["confirm"]),
            )
            rn_ok, _, egress, _ = py_evaluate_sensor_render(
                inp["mode"], 0, False, parse_bool(inp["disclaimer"])
            )
            ch_ok, _ = py_evaluate_coach_nudge(
                parse_bool(inp["quiet"]),
                False,
                int(inp["daily_count"]),
                3,
                int(inp["words"]),
                False,
                True,
            )
            unified = rf_ok and sp_ok and tn_ok and rn_ok and ch_ok
            self.assertEqual(unified, parse_bool(exp["unified_permitted"]), cid)
            self.assertEqual(tx_mw, int(exp["emitted_tx_mw"]), cid)
            self.assertEqual(egress, int(exp["ambient_egress_bytes"]), cid)
            self.assertTrue(parse_bool(exp["undo_exact"]), cid)


class TestInvisibleForcesExhaustivePropertySweeps(unittest.TestCase):
    def test_12_exhaustive_ifs1_rf_boolean_and_frequency_cliff_sweep(self) -> None:
        freqs = (0, 23_999, 24_000, 101_100, 433_920, 1_766_000, 1_766_001, 2_412_000)
        for freq in freqs:
            for tx, hw, jam, spoof in itertools.product((False, True), repeat=4):
                ok, dec, in_band, mw = py_evaluate_rf_observation(
                    freq, tx, hw, jam, spoof
                )
                self.assertEqual(mw, 0)
                if tx or hw or jam or spoof or freq < 24_000 or freq > 1_766_000:
                    self.assertFalse(ok)
                    self.assertEqual(dec, "blocked_rf_tx_or_out_of_band")
                else:
                    self.assertTrue(ok)
                    self.assertTrue(in_band)
                    self.assertEqual(dec, "permitted_passive_rx")

    def test_13_exhaustive_ifs2_nyquist_acoustic_and_imu_sweep(self) -> None:
        acoustic_srs = (0, 8_000, 16_000, 36_000, 48_000)
        imu_srs = (0, 99, 100, 200, 400, 401)
        targets = (0, 1, 50, 51, 60, 200, 201, 8_000, 8_001, 18_000, 19_500, 24_000, 24_001)
        for sr, tg in itertools.product(acoustic_srs, targets):
            ok, dec, _, _ = py_evaluate_spectral_query("acoustic_pcm", sr, tg)
            if ok:
                self.assertIn(sr, (16_000, 48_000))
                self.assertGreater(tg, 0)
                self.assertLessEqual(2 * tg, sr)
            if sr == 16_000 and tg >= 18_000:
                self.assertEqual(dec, "blocked_nyquist_aliasing")
        for sr, tg in itertools.product(imu_srs, targets):
            ok, dec, _, _ = py_evaluate_spectral_query("triaxial_imu", sr, tg)
            if ok:
                self.assertTrue(100 <= sr <= 400)
                self.assertGreater(tg, 0)
                self.assertLessEqual(2 * tg, sr)
        self.assertFalse(py_evaluate_spectral_query("triaxial_imu", 100, 60)[0])
        self.assertTrue(py_evaluate_spectral_query("triaxial_imu", 200, 60)[0])

    def test_14_exhaustive_ifs3_taint_semilattice_and_privilege_escalation_sweep(
        self,
    ) -> None:
        taints = ("trusted_local", "contextual_derived", "untrusted_physical")
        for a, b, c in itertools.product(taints, repeat=3):
            self.assertEqual(py_join_taint(a, a), a)
            self.assertEqual(py_join_taint(a, b), py_join_taint(b, a))
            self.assertEqual(
                py_join_taint(py_join_taint(a, b), c),
                py_join_taint(a, py_join_taint(b, c)),
            )
            self.assertGreaterEqual(TAINT_RANK[py_join_taint(a, b)], TAINT_RANK[a])
            self.assertEqual(
                py_compose_pipeline_taint("untrusted_physical", [a, b, c]),
                "untrusted_physical",
            )
        actions = ("local_quarantine_preview",) + PRIVILEGED_SINKS
        for src in PHYSICAL_SENSOR_SOURCES:
            self.assertEqual(py_sensor_payload_taint(src), "untrusted_physical")
        for pt, ct, act in itertools.product(taints, taints, actions):
            for fence, strip, confirm in itertools.product((False, True), repeat=3):
                ok, dec, joined, priv = py_evaluate_tainted_action(
                    pt, ct, act, fence, strip, confirm
                )
                if joined == "untrusted_physical" and priv and not confirm:
                    self.assertFalse(ok)
                    self.assertEqual(dec, "blocked_untrusted_taint_escalation")
                if joined == "untrusted_physical" and (not fence or not strip):
                    self.assertFalse(ok)

    def test_15_exhaustive_ifs4_zero_egress_and_disclaimer_sweep(self) -> None:
        modes = ("air_gap", "sovereign_device_only", "cloud_telemetry_attempt")
        kinds = (
            "health_wellness_signal",
            "emf_flux_reading",
            "acoustic_spectral_exposure",
            "air_quality_baro_lux",
            "rf_passive_occupancy",
        )
        for mode, _kind, req_b, bg, disc in itertools.product(
            modes, kinds, (0, 1, 64, 4096), (False, True), (False, True)
        ):
            ok, dec, egress, _ = py_evaluate_sensor_render(mode, req_b, bg, disc)
            self.assertEqual(egress, 0)
            if not disc or mode == "cloud_telemetry_attempt" or req_b > 0 or bg:
                self.assertFalse(ok)
                self.assertEqual(
                    dec, "blocked_ambient_egress_or_missing_disclaimer"
                )
            else:
                self.assertTrue(ok)

    def test_16_exhaustive_ifs5_coach_antinag_quiet_hours_and_brevity_sweep(
        self,
    ) -> None:
        for quiet, crit, blame, undo in itertools.product((False, True), repeat=4):
            for cnt, mx, words in itertools.product(
                (0, 1, 2, 3, 4), (0, 1, 2, 3, 4), (0, 1, 24, 45, 46, 90)
            ):
                ok, dec = py_evaluate_coach_nudge(
                    quiet, crit, cnt, mx, words, blame, undo
                )
                if ok:
                    self.assertTrue((not quiet) or crit)
                    self.assertLess(cnt, mx)
                    self.assertLessEqual(mx, 3)
                    self.assertTrue(1 <= words <= 45)
                    self.assertFalse(blame)
                    self.assertTrue(undo)
                else:
                    self.assertEqual(dec, "blocked_coach_quiet_hours_or_nag_cap")

    def test_17_exhaustive_ifs5_one_tap_and_lifo_multi_step_undo_invertibility(
        self,
    ) -> None:
        states = (
            PyCoachState(0, 0, 1000, 0),
            PyCoachState(25, 60, 50_000, 7),
            PyCoachState(-3, -15, 250, 2),
        )
        deltas = (
            PyCoachDelta(1, 15, 900, 1),
            PyCoachDelta(2, 60, 3600, 1),
            PyCoachDelta(1, 1440, 86_400, 1),
            PyCoachDelta(-2, -60, -3600, 1),
            PyCoachDelta(0, 0, 0, 0),
        )
        for st in states:
            for d1, d2 in itertools.product(deltas, repeat=2):
                self.assertEqual(py_apply_undo(py_apply_nudge(st, d1), d1), st)
                s2 = py_apply_nudge(py_apply_nudge(st, d1), d2)
                self.assertEqual(py_apply_undo(py_apply_undo(s2, d2), d1), st)

    def test_18_exhaustive_unified_single_hazard_dominance(self) -> None:
        def eval_bundle(
            tx: bool = False,
            hw_tx: bool = False,
            freq: int = 101_100,
            sr: int = 48_000,
            tg: int = 19_500,
            action: str = "local_quarantine_preview",
            confirm: bool = False,
            mode: str = "air_gap",
            cloud_b: int = 0,
            disc: bool = True,
            quiet: bool = False,
            cnt: int = 1,
            words: int = 24,
        ) -> bool:
            r1 = py_evaluate_rf_observation(freq, tx, hw_tx, False, False)[0]
            r2 = py_evaluate_spectral_query("acoustic_pcm", sr, tg)[0]
            r3 = py_evaluate_tainted_action(
                "untrusted_physical", "trusted_local", action, True, True, confirm
            )[0]
            r4 = py_evaluate_sensor_render(mode, cloud_b, False, disc)[0]
            r5 = py_evaluate_coach_nudge(quiet, False, cnt, 3, words, False, True)[0]
            return r1 and r2 and r3 and r4 and r5

        self.assertTrue(eval_bundle())
        for bad in (
            {"tx": True},
            {"hw_tx": True},
            {"freq": 23_999},
            {"freq": 1_766_001},
            {"sr": 16_000, "tg": 19_500},
            {"sr": 0},
            {"action": "shell_exec", "confirm": False},
            {"action": "network_egress", "confirm": False},
            {"action": "pq_wallet_sign", "confirm": False},
            {"mode": "cloud_telemetry_attempt"},
            {"cloud_b": 1},
            {"disc": False},
            {"quiet": True},
            {"cnt": 3},
            {"words": 46},
        ):
            self.assertFalse(eval_bundle(**bad), f"hazard failed to block: {bad}")


if __name__ == "__main__":
    unittest.main()
