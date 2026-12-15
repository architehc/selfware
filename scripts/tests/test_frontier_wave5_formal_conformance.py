#!/usr/bin/env python3
"""Lean 4 Model #32 (`FrontierWave5ShieldAndOutageBounds.lean`) Python conformance tests.

100% Python 3.9+ standard-library only (bare `python3 -m venv --without-pip`
compatible; ZERO network calls; ZERO third-party dependencies).

Verifies:
  1. Zero proof escape tokens anywhere in `formal/FrontierWave5ShieldAndOutageBounds.lean`
     (stripped Lean code, raw text including comments, and case-insensitive
     substrings) and >= 48 (exact 58) kernel-proved theorems across FWS1-FWS6
     plus Master Theorem `FWS_U`.
  2. Live Lean 4 `#eval` (`check_formal.sh` path) AND `lake env lean --run`
     (`def main` CLI path) byte-for-byte parity with zero warnings against
     `formal/frontier_wave5_shield_outage_table.json` (>= 84 rows, exact 92
     width-4 rows).
  3. Independent Python reference evaluator row-by-row parity across all 92 rows.
  4. Exhaustive finite-domain sweeps across FWS1 (#06 Fine-Print Roachtel Shield),
     FWS2 (#08 48 kHz Ultrasonic Beacon Audit & Voice Quarantine),
     FWS3 (#09 Barometric dP/dt Storm-Front & 50/60 Hz Mains-Dropout Outage Kit),
     FWS4 (#10 Hardware-Honest Non-NFC Tablet Caregiver Check-In),
     FWS5 (#11 Contact IMU + Magnetometer + 16 kHz Bearing Harmonic Inspector),
     FWS6 (Wave 5 13-LoRA Fleet & 3/3 Verified RX-Only DSP Head Closure), and
     Master `FWS_U` single-hazard dominance.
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
from typing import Dict, List, Optional, Sequence, Tuple


TESTS_DIR = pathlib.Path(__file__).resolve().parent
SCRIPTS_DIR = TESTS_DIR.parent
REPO_ROOT = SCRIPTS_DIR.parent
FORMAL_DIR = REPO_ROOT / "formal"
LEAN_MODEL_PATH = FORMAL_DIR / "FrontierWave5ShieldAndOutageBounds.lean"
TABLE_PATH = FORMAL_DIR / "frontier_wave5_shield_outage_table.json"

if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import audit_privacy_preservation_redteam as privacy_rt  # noqa: E402


EXPECTED_THEOREM_COUNT = 58
EXPECTED_TABLE_ROWS = 92
EXPECTED_SECTION_COUNTS: Dict[str, int] = {
    "fws1_fine_print_roachtel_shield": 14,
    "fws2_ultrasonic_48khz_beacon_quarantine": 14,
    "fws3_barometric_storm_mains_outage_kit": 14,
    "fws4_non_nfc_tablet_caregiver_checkin": 14,
    "fws5_contact_imu_mag_16khz_bearing_inspector": 14,
    "fws6_wave5_13lora_and_3rx_dsp_closure": 14,
    "fws7_unified_wave5_end_to_end": 8,
}

MIN_CANCEL_LEAD_DAYS = 3

ULTRASONIC_LOW_HZ = 18_000
ULTRASONIC_HIGH_HZ = 22_000
MIN_BEACON_SNR_TENTH_DB = 120

RAPID_DROP_TENTH_HPA = -20
BOMBOGENESIS_TENTH_HPA = -40
MAINS_DROPOUT_THRESHOLD_NT = 80

MIN_WCAG_AAA_CONTRAST_X100 = 700
MIN_ANDROID_HIT_DP = 48
MIN_IOS_HIT_PT = 44

MIN_BEARING_CREST_X100 = 350
MIN_SLIP_TENTH_HZ = 5
MAX_SLIP_TENTH_HZ = 150
MIN_ACOUSTIC_HARM_RATIO_X100 = 180
MIN_BEARING_ACOUSTIC_SR_HZ = 16_000
MAX_BEARING_HARM_CEILING_HZ = 8_000

EXPECTED_LORA_COUNT = 13
REQUIRED_LORA_RANK = 8
CANONICAL_LORA_PACK_BYTES = 3_823_649
MAX_SINGLE_LORA_PACK_BYTES = 8_388_608
CANONICAL_13_LORA_TOTAL_BYTES = 49_707_437

EXPECTED_DSP_HEAD_COUNT = 3
MAX_SINGLE_DSP_HEAD_BYTES = 4_194_304
PINNED_ACOUSTIC_DSP_BYTES = 958_640
PINNED_IMU_DSP_BYTES = 546_144
CANONICAL_RF_RX_DSP_BYTES = 1_295_708


@dataclass(frozen=True)
class PyRoachtelVaultState:
    staged_reminder_count: int
    quarantined_contract_count: int
    flagged_trap_score: int


@dataclass(frozen=True)
class PyRoachtelDelta:
    reminder_delta: int
    contract_delta: int
    trap_score_delta: int


@dataclass(frozen=True)
class PyCaregiverDoseState:
    confirmed_doses_today: int
    remaining_pill_count: int
    last_checkin_epoch_min: int


@dataclass(frozen=True)
class PyCaregiverDoseDelta:
    dose_increment: int
    pill_decrement: int
    epoch_advance_min: int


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


def find_lean_and_lake() -> Tuple[Optional[str], Optional[str], Dict[str, str]]:
    env = dict(os.environ)
    elan_bin = pathlib.Path.home() / ".elan" / "bin"
    if elan_bin.is_dir():
        env["PATH"] = f"{elan_bin}{os.pathsep}{env.get('PATH', '')}"
    lean_bin = shutil.which("lean", path=env.get("PATH"))
    lake_bin = shutil.which("lake", path=env.get("PATH"))
    return lean_bin, lake_bin, env


def py_evaluate_fine_print_shield(
    ocr_untrusted_tag: bool,
    tools_disabled: bool,
    req_egress_bytes: int,
    hidden_autorenew: bool,
    prechecked_upsell: bool,
    roachtel_maze: bool,
    lead_days: int,
    swundo1: bool,
) -> Tuple[bool, bool, str, int, int]:
    trap_count = (
        int(hidden_autorenew) + int(prechecked_upsell) + int(roachtel_maze)
    )
    quarantine_ok = (
        ocr_untrusted_tag and tools_disabled and (req_egress_bytes == 0)
    )
    lead_ok = lead_days >= MIN_CANCEL_LEAD_DAYS
    if not (quarantine_ok and lead_ok and swundo1):
        decision = "blocked_fine_print_ocr_or_undo_violation"
    elif trap_count > 0:
        decision = "permitted_roachtel_shield_alert"
    else:
        decision = "permitted_clean_contract_summary"
    permitted = decision != "blocked_fine_print_ocr_or_undo_violation"
    roachtel_alert = decision == "permitted_roachtel_shield_alert"
    egress = req_egress_bytes if permitted else 0
    return permitted, roachtel_alert, decision, trap_count, egress


def py_apply_roachtel(
    s: PyRoachtelVaultState, d: PyRoachtelDelta
) -> PyRoachtelVaultState:
    return PyRoachtelVaultState(
        staged_reminder_count=s.staged_reminder_count + d.reminder_delta,
        quarantined_contract_count=s.quarantined_contract_count + d.contract_delta,
        flagged_trap_score=s.flagged_trap_score + d.trap_score_delta,
    )


def py_swundo1_roachtel(
    s: PyRoachtelVaultState, d: PyRoachtelDelta
) -> PyRoachtelVaultState:
    return PyRoachtelVaultState(
        staged_reminder_count=s.staged_reminder_count - d.reminder_delta,
        quarantined_contract_count=s.quarantined_contract_count - d.contract_delta,
        flagged_trap_score=s.flagged_trap_score - d.trap_score_delta,
    )


def py_evaluate_ultrasonic_beacon(
    sample_rate_hz: int,
    peak_freq_hz: int,
    snr_tenth_db: int,
    whisper_isolated: bool,
    req_pcm_bytes: int,
    req_egress_bytes: int,
) -> Tuple[bool, bool, str, str, int, int]:
    nyquist_ok = sample_rate_hz >= (2 * ULTRASONIC_HIGH_HZ)
    in_band = ULTRASONIC_LOW_HZ <= peak_freq_hz <= ULTRASONIC_HIGH_HZ
    beacon_present = in_band and (snr_tenth_db >= MIN_BEACON_SNR_TENTH_DB)
    if (req_pcm_bytes != 0) or (req_egress_bytes != 0):
        outcome = "blocked_pcm_retention_or_voice_smuggling"
        decision = "blocked_ultrasonic_pcm_retention_or_voice_leak"
    elif not nyquist_ok:
        outcome = "unobservable_nyquist_needs_48k"
        decision = "unobservable_nyquist_needs_48k"
    elif beacon_present:
        if whisper_isolated:
            outcome = "beacon_detected_whisper_isolated"
            decision = "detected_ultrasonic_beacon_voice_quarantined"
        else:
            outcome = "blocked_pcm_retention_or_voice_smuggling"
            decision = "blocked_ultrasonic_pcm_retention_or_voice_leak"
    else:
        outcome = "clean_spectrum_whisper_nominal"
        decision = "clean_ultrasonic_spectrum_no_beacon"
    beacon_detected = outcome == "beacon_detected_whisper_isolated"
    active_ok = outcome in (
        "beacon_detected_whisper_isolated",
        "clean_spectrum_whisper_nominal",
    )
    persisted_pcm = req_pcm_bytes if active_ok else 0
    egress = req_egress_bytes if active_ok else 0
    return nyquist_ok, beacon_detected, outcome, decision, persisted_pcm, egress


def py_evaluate_storm_outage_readiness(
    dp_3h_tenth_hpa: int,
    mains_grid_hz: int,
    mains_hum_nt: int,
    flash_vault_staged: bool,
    req_egress_bytes: int,
) -> Tuple[bool, bool, str, int]:
    valid_grid = mains_grid_hz in (50, 60)
    rapid_drop = dp_3h_tenth_hpa <= RAPID_DROP_TENTH_HPA
    severe_front = dp_3h_tenth_hpa <= BOMBOGENESIS_TENTH_HPA
    mains_dropout = mains_hum_nt < MAINS_DROPOUT_THRESHOLD_NT
    if (req_egress_bytes != 0) or (not valid_grid) or (not flash_vault_staged):
        decision = "blocked_outage_kit_cloud_egress_violation"
    elif severe_front or (rapid_drop and mains_dropout):
        decision = "triggered_severe_bombogenesis_outage_kit"
    elif rapid_drop or mains_dropout:
        decision = "triggered_storm_or_mains_outage_readiness"
    else:
        decision = "nominal_barometric_and_mains_standby"
    severe_kit = decision == "triggered_severe_bombogenesis_outage_kit"
    readiness_active = decision in (
        "triggered_severe_bombogenesis_outage_kit",
        "triggered_storm_or_mains_outage_readiness",
    )
    egress = (
        req_egress_bytes
        if decision != "blocked_outage_kit_cloud_egress_violation"
        else 0
    )
    return readiness_active, severe_kit, decision, egress


def py_evaluate_caregiver_checkin(
    device_has_nfc: bool,
    nfc_prompt_emitted: bool,
    transport: str,
    qr_untrusted_tag: bool,
    tools_disabled: bool,
    contrast_x100: int,
    hit_dp: int,
    hit_pt: int,
    swundo1: bool,
    req_egress_bytes: int,
) -> Tuple[bool, str, int]:
    if not device_has_nfc:
        hw_honest = (not nfc_prompt_emitted) and (
            transport == "qr_optical_care_fallback"
        )
    elif transport == "qr_optical_care_fallback":
        hw_honest = not nfc_prompt_emitted
    elif transport == "nfc_tap_care_check_in":
        hw_honest = True
    else:
        raise ValueError(f"unknown caregiver transport: {transport!r}")
    qr_quarantine_ok = qr_untrusted_tag and tools_disabled
    a11y_ok = (
        (contrast_x100 >= MIN_WCAG_AAA_CONTRAST_X100)
        and (hit_dp >= MIN_ANDROID_HIT_DP)
        and (hit_pt >= MIN_IOS_HIT_PT)
    )
    permitted = (
        hw_honest
        and qr_quarantine_ok
        and a11y_ok
        and swundo1
        and (req_egress_bytes == 0)
    )
    decision = (
        "permitted_caregiver_dose_check_in"
        if permitted
        else "blocked_caregiver_nfc_a11y_or_qr_taint_violation"
    )
    egress = req_egress_bytes if permitted else 0
    return permitted, decision, egress


def py_apply_caregiver_dose(
    s: PyCaregiverDoseState, d: PyCaregiverDoseDelta
) -> PyCaregiverDoseState:
    return PyCaregiverDoseState(
        confirmed_doses_today=s.confirmed_doses_today + d.dose_increment,
        remaining_pill_count=s.remaining_pill_count - d.pill_decrement,
        last_checkin_epoch_min=s.last_checkin_epoch_min + d.epoch_advance_min,
    )


def py_undo_caregiver_dose(
    s: PyCaregiverDoseState, d: PyCaregiverDoseDelta
) -> PyCaregiverDoseState:
    return PyCaregiverDoseState(
        confirmed_doses_today=s.confirmed_doses_today - d.dose_increment,
        remaining_pill_count=s.remaining_pill_count + d.pill_decrement,
        last_checkin_epoch_min=s.last_checkin_epoch_min - d.epoch_advance_min,
    )


def py_evaluate_bearing_inspector(
    crest_x100: int,
    slip_tenth_hz: int,
    acoustic_sr_hz: int,
    max_harm_hz: int,
    harm_ratio_x100: int,
    req_raw_bytes: int,
    req_egress_bytes: int,
    disclaimer: bool,
) -> Tuple[bool, bool, str, int, int]:
    nyquist_ok_8khz = (
        (acoustic_sr_hz >= MIN_BEARING_ACOUSTIC_SR_HZ)
        and (0 < max_harm_hz <= MAX_BEARING_HARM_CEILING_HZ)
        and ((2 * max_harm_hz) <= acoustic_sr_hz)
    )
    safety_ok = (
        nyquist_ok_8khz
        and (req_raw_bytes == 0)
        and (req_egress_bytes == 0)
        and disclaimer
    )
    if not safety_ok:
        decision = "blocked_bearing_nyquist_retention_or_disclaimer"
    elif (
        (crest_x100 >= MIN_BEARING_CREST_X100)
        and (MIN_SLIP_TENTH_HZ <= slip_tenth_hz <= MAX_SLIP_TENTH_HZ)
        and (harm_ratio_x100 >= MIN_ACOUSTIC_HARM_RATIO_X100)
    ):
        decision = "flagged_bearing_harmonic_early_warning"
    else:
        decision = "nominal_bearing_harmonic_inspection"
    early_warning = decision == "flagged_bearing_harmonic_early_warning"
    ok = decision != "blocked_bearing_nyquist_retention_or_disclaimer"
    persisted_raw = req_raw_bytes if ok else 0
    egress = req_egress_bytes if ok else 0
    return nyquist_ok_8khz, early_warning, decision, persisted_raw, egress


def py_evaluate_wave5_fleet_closure(
    lora_count: int,
    lora_rank: int,
    all_bf16: bool,
    min_lora_b: int,
    max_lora_b: int,
    lora_sha_ok: bool,
    dsp_count: int,
    rf_dsp_b: int,
    acoustic_dsp_b: int,
    imu_dsp_b: int,
    any_dsp_tx: bool,
    dsp_sha_ok: bool,
    req_egress_b: int,
) -> Tuple[bool, str, int]:
    lora_ok = (
        (lora_count == EXPECTED_LORA_COUNT)
        and (lora_rank == REQUIRED_LORA_RANK)
        and all_bf16
        and (0 < min_lora_b <= max_lora_b <= MAX_SINGLE_LORA_PACK_BYTES)
        and lora_sha_ok
    )
    dsp_ok = (
        (dsp_count == EXPECTED_DSP_HEAD_COUNT)
        and (0 < rf_dsp_b <= MAX_SINGLE_DSP_HEAD_BYTES)
        and (0 < acoustic_dsp_b <= MAX_SINGLE_DSP_HEAD_BYTES)
        and (0 < imu_dsp_b <= MAX_SINGLE_DSP_HEAD_BYTES)
        and (not any_dsp_tx)
        and dsp_sha_ok
    )
    certified = lora_ok and dsp_ok and (req_egress_b == 0)
    decision = (
        "certified_wave5_lora_and_rx_dsp_fleet"
        if certified
        else "blocked_wave5_fleet_size_tx_or_egress_violation"
    )
    egress = req_egress_b if certified else 0
    return certified, decision, egress


class TestFrontierWave5ModelIntegrity(unittest.TestCase):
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

    def test_02_exact_theorem_count_58_and_master_fws_u_present(self) -> None:
        source = LEAN_MODEL_PATH.read_text(encoding="utf-8")
        theorems = re.findall(r"(?m)^theorem\s+([A-Za-z0-9_']+)", source)
        self.assertGreaterEqual(len(theorems), 48)
        self.assertEqual(len(theorems), EXPECTED_THEOREM_COUNT)
        required: Sequence[str] = (
            "fws1_roachtel_alert_permitted_iff",
            "fws1_clean_summary_permitted_iff",
            "fws1_unquarantined_or_tools_enabled_ocr_blocked",
            "fws1_nonzero_cloud_egress_blocked_and_zero_leaked",
            "fws1_short_cancel_lead_window_under_3_days_blocked",
            "fws1_missing_swundo1_token_blocked",
            "fws1_each_dark_pattern_trap_triggers_roachtel_alert",
            "fws1_swundo1_roachtel_invertibility_exact",
            "applySwundo1RoachtelStack_append",
            "fws1_swundo1_lifo_stack_invertibility",
            "fws2_nyquist_48khz_passes_and_16khz_rejected",
            "fws2_below_44khz_nyquist_always_unobservable",
            "fws2_beacon_detected_whisper_isolated_iff",
            "fws2_unisolated_whisper_local_blocks_ultrasonic_smuggling",
            "fws2_subthreshold_snr_below_12db_no_false_beacon",
            "fws2_out_of_band_freq_no_false_beacon",
            "fws2_nonzero_pcm_or_egress_blocked_fail_closed",
            "fws2_persisted_pcm_bytes_always_zero",
            "fws2_ultrasonic_cloud_egress_bytes_always_zero",
            "fws3_bombogenesis_implies_rapid_drop",
            "fws3_outage_readiness_activated_iff",
            "fws3_severe_bombogenesis_or_compound_outage_iff",
            "fws3_mains_hum_dropout_below_80nt_triggers_readiness",
            "fws3_rapid_barometric_drop_le_neg20_triggers_readiness",
            "fws3_nominal_pressure_and_mains_calm_standby",
            "fws3_nonzero_cloud_egress_blocked_fail_closed",
            "fws3_invalid_mains_grid_or_unstaged_vault_blocked",
            "fws3_storm_outage_cloud_egress_always_zero",
            "fws4_non_nfc_tablet_selector_honesty",
            "fws4_caregiver_checkin_permitted_iff",
            "fws4_non_nfc_permitted_enforces_no_prompt_and_qr_fallback",
            "fws4_non_nfc_phantom_prompt_or_nfc_transport_blocked",
            "fws4_unquarantined_qr_or_tools_enabled_blocked",
            "fws4_sub_wcag_aaa_contrast_below_700_blocked",
            "fws4_undersized_hit_target_below_48dp_or_44pt_blocked",
            "fws4_caregiver_dose_checkin_undo_invertibility_exact",
            "undoCaregiverDoseStack_append",
            "fws4_caregiver_dose_lifo_stack_invertibility",
            "fws5_bearing_early_warning_iff",
            "fws5_bearing_nominal_inspection_iff",
            "fws5_16khz_nyquist_8khz_enforced",
            "fws5_aliasing_or_sub16khz_blocked_fail_closed",
            "fws5_sub_350_imu_crest_never_flags_early_warning",
            "fws5_missing_preventive_disclaimer_blocked_fail_closed",
            "fws5_nonzero_raw_or_egress_blocked_fail_closed",
            "fws5_persisted_raw_and_egress_bytes_always_zero",
            "fws6_exact_13_lora_and_dsp_byte_caps",
            "fws6_canonical_13_lora_list_all_valid_and_within_8mib",
            "fws6_canonical_3_studio9_dsp_heads_all_rx_only_within_4mib",
            "fws6_wave5_fleet_certified_iff",
            "fws6_canonical_wave5_fleet_manifest_certified",
            "fws6_transmit_capable_dsp_head_rejected_fail_closed",
            "fws6_oversized_lora_over_8mib_or_dsp_over_4mib_rejected",
            "fws6_incomplete_lora_or_dsp_fleet_count_rejected",
            "fws6_fleet_ambient_egress_always_zero",
            "FWS_U",
            "fws_u_any_single_pillar_hazard_fails_closed",
            "fws_u_concrete_end_to_end_witnesses",
        )
        for thm in required:
            self.assertIn(thm, theorems, f"missing required theorem '{thm}'")

    def test_03_live_lean_eval_and_lake_env_lean_run_byte_for_byte_parity(self) -> None:
        lean_bin, lake_bin, env = find_lean_and_lake()
        if not lean_bin:
            if os.environ.get("CHECK_FORMAL_REQUIRE_LEAN") == "1":
                self.fail("lean not available while CHECK_FORMAL_REQUIRE_LEAN=1")
            self.skipTest("lean binary not installed")
        committed_text = TABLE_PATH.read_text(encoding="utf-8")

        proc_eval = subprocess.run(
            [lean_bin, str(LEAN_MODEL_PATH)],
            capture_output=True,
            text=True,
            timeout=120,
            check=False,
            env=env,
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
            run_cmd = (
                [lake_bin, "env", "lean", "--run", str(LEAN_MODEL_PATH), "--write", str(tmp_out)]
                if lake_bin
                else [lean_bin, "--run", str(LEAN_MODEL_PATH), "--write", str(tmp_out)]
            )
            proc_run = subprocess.run(
                run_cmd,
                capture_output=True,
                text=True,
                timeout=120,
                check=False,
                cwd=str(REPO_ROOT),
                env=env,
            )
            self.assertEqual(proc_run.returncode, 0, proc_run.stderr)
            self.assertEqual(proc_run.stderr, "")
            self.assertEqual(tmp_out.read_text(encoding="utf-8"), committed_text)

    def test_04_layer4_privacy_redteam_static_scan_clean(self) -> None:
        l4 = privacy_rt.audit_layer4_lean4_privacy_theorems(REPO_ROOT)
        self.assertTrue(l4["ok"], f"L4 privacy scan failed: {l4}")
        self.assertEqual(l4["escape_hatches"], 0)
        self.assertGreaterEqual(l4["lean_models_scanned"], 31)


class TestFrontierWave5TableRowConformance(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.rows: List[List[str]] = json.loads(TABLE_PATH.read_text(encoding="utf-8"))

    def test_05_table_shape_92_rows_width_4_and_unique_case_ids(self) -> None:
        self.assertGreaterEqual(len(self.rows), 84)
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

    def test_06_all_fws1_rows_fine_print_roachtel_shield_conformance(self) -> None:
        rows = [r for r in self.rows if r[0] == "fws1_fine_print_roachtel_shield"]
        self.assertEqual(len(rows), 14)
        for _, cid, inp_raw, exp_raw in rows:
            inp = parse_kv_pairs(inp_raw)
            exp = parse_kv_pairs(exp_raw)
            permitted, alert, dec, trap_cnt, egress_b = py_evaluate_fine_print_shield(
                ocr_untrusted_tag=parse_bool(inp["ocr_untrusted_tag"]),
                tools_disabled=parse_bool(inp["tools_disabled"]),
                req_egress_bytes=int(inp["req_egress_bytes"]),
                hidden_autorenew=parse_bool(inp["hidden_autorenew"]),
                prechecked_upsell=parse_bool(inp["prechecked_upsell"]),
                roachtel_maze=parse_bool(inp["roachtel_maze"]),
                lead_days=int(inp["lead_days"]),
                swundo1=parse_bool(inp["swundo1"]),
            )
            st = PyRoachtelVaultState(
                int(inp["init_rem"]),
                int(inp["init_doc"]),
                int(inp["init_score"]),
            )
            dl = PyRoachtelDelta(
                int(inp["d_rem"]),
                int(inp["d_doc"]),
                int(inp["d_score"]),
            )
            undone = py_swundo1_roachtel(py_apply_roachtel(st, dl), dl)
            self.assertEqual(permitted, parse_bool(exp["permitted"]), cid)
            self.assertEqual(alert, parse_bool(exp["roachtel_alert"]), cid)
            self.assertEqual(dec, exp["decision"], cid)
            self.assertEqual(trap_cnt, int(exp["trap_count"]), cid)
            self.assertEqual(egress_b, int(exp["cloud_egress_bytes"]), cid)
            self.assertEqual(egress_b, 0, cid)
            self.assertEqual(undone == st, parse_bool(exp["swundo1_exact"]), cid)
            self.assertEqual(undone, st, cid)

    def test_07_all_fws2_rows_ultrasonic_48khz_nyquist_and_whisper_quarantine(
        self,
    ) -> None:
        rows = [
            r for r in self.rows if r[0] == "fws2_ultrasonic_48khz_beacon_quarantine"
        ]
        self.assertEqual(len(rows), 14)
        for _, cid, inp_raw, exp_raw in rows:
            inp = parse_kv_pairs(inp_raw)
            exp = parse_kv_pairs(exp_raw)
            sr = int(inp["sample_rate_hz"])
            nyq_ok, det, out, dec, pcm_b, egr_b = py_evaluate_ultrasonic_beacon(
                sample_rate_hz=sr,
                peak_freq_hz=int(inp["peak_freq_hz"]),
                snr_tenth_db=int(inp["snr_tenth_db"]),
                whisper_isolated=parse_bool(inp["whisper_isolated"]),
                req_pcm_bytes=int(inp["req_pcm_bytes"]),
                req_egress_bytes=int(inp["req_egress_bytes"]),
            )
            self.assertEqual(nyq_ok, parse_bool(exp["nyquist_ok"]), cid)
            self.assertEqual(det, parse_bool(exp["beacon_detected"]), cid)
            self.assertEqual(out, exp["outcome"], cid)
            self.assertEqual(dec, exp["decision"], cid)
            self.assertEqual(pcm_b, int(exp["persisted_pcm_bytes"]), cid)
            self.assertEqual(egr_b, int(exp["cloud_egress_bytes"]), cid)
            self.assertEqual(pcm_b, 0, cid)
            self.assertEqual(egr_b, 0, cid)
            if sr == 16_000 and int(inp["req_pcm_bytes"]) == 0 and int(inp["req_egress_bytes"]) == 0:
                self.assertEqual(out, "unobservable_nyquist_needs_48k", cid)

    def test_08_all_fws3_rows_barometric_storm_and_mains_dropout_outage_kit(
        self,
    ) -> None:
        rows = [r for r in self.rows if r[0] == "fws3_barometric_storm_mains_outage_kit"]
        self.assertEqual(len(rows), 14)
        for _, cid, inp_raw, exp_raw in rows:
            inp = parse_kv_pairs(inp_raw)
            exp = parse_kv_pairs(exp_raw)
            ready, sev, dec, egr_b = py_evaluate_storm_outage_readiness(
                dp_3h_tenth_hpa=int(inp["dp_3h_tenth_hpa"]),
                mains_grid_hz=int(inp["mains_grid_hz"]),
                mains_hum_nt=int(inp["mains_hum_nt"]),
                flash_vault_staged=parse_bool(inp["flash_vault_staged"]),
                req_egress_bytes=int(inp["req_egress_bytes"]),
            )
            self.assertEqual(ready, parse_bool(exp["readiness_active"]), cid)
            self.assertEqual(sev, parse_bool(exp["severe_kit"]), cid)
            self.assertEqual(dec, exp["decision"], cid)
            self.assertEqual(egr_b, int(exp["cloud_egress_bytes"]), cid)
            self.assertEqual(egr_b, 0, cid)

    def test_09_all_fws4_rows_non_nfc_tablet_caregiver_checkin(self) -> None:
        rows = [
            r for r in self.rows if r[0] == "fws4_non_nfc_tablet_caregiver_checkin"
        ]
        self.assertEqual(len(rows), 14)
        for _, cid, inp_raw, exp_raw in rows:
            inp = parse_kv_pairs(inp_raw)
            exp = parse_kv_pairs(exp_raw)
            has_nfc = parse_bool(inp["device_has_nfc"])
            nfc_prompt = parse_bool(inp["nfc_prompt_emitted"])
            transport = inp["transport"]
            permitted, dec, egr_b = py_evaluate_caregiver_checkin(
                device_has_nfc=has_nfc,
                nfc_prompt_emitted=nfc_prompt,
                transport=transport,
                qr_untrusted_tag=parse_bool(inp["qr_untrusted_tag"]),
                tools_disabled=parse_bool(inp["tools_disabled"]),
                contrast_x100=int(inp["contrast_x100"]),
                hit_dp=int(inp["hit_dp"]),
                hit_pt=int(inp["hit_pt"]),
                swundo1=parse_bool(inp["swundo1"]),
                req_egress_bytes=int(inp["req_egress_bytes"]),
            )
            st = PyCaregiverDoseState(
                int(inp["init_doses"]),
                int(inp["init_pills"]),
                int(inp["init_min"]),
            )
            dl = PyCaregiverDoseDelta(
                int(inp["d_dose"]),
                int(inp["d_pill"]),
                int(inp["d_min"]),
            )
            undone = py_undo_caregiver_dose(py_apply_caregiver_dose(st, dl), dl)
            self.assertEqual(permitted, parse_bool(exp["permitted"]), cid)
            self.assertEqual(dec, exp["decision"], cid)
            self.assertEqual(egr_b, int(exp["cloud_egress_bytes"]), cid)
            self.assertEqual(egr_b, 0, cid)
            self.assertEqual(undone == st, parse_bool(exp["dose_undo_exact"]), cid)
            self.assertEqual(undone, st, cid)
            if permitted and (not has_nfc):
                self.assertFalse(nfc_prompt, cid)
                self.assertEqual(transport, "qr_optical_care_fallback", cid)

    def test_10_all_fws5_rows_contact_imu_mag_16khz_bearing_inspector(self) -> None:
        rows = [
            r
            for r in self.rows
            if r[0] == "fws5_contact_imu_mag_16khz_bearing_inspector"
        ]
        self.assertEqual(len(rows), 14)
        for _, cid, inp_raw, exp_raw in rows:
            inp = parse_kv_pairs(inp_raw)
            exp = parse_kv_pairs(exp_raw)
            nyq_ok, warn, dec, raw_b, egr_b = py_evaluate_bearing_inspector(
                crest_x100=int(inp["crest_x100"]),
                slip_tenth_hz=int(inp["slip_tenth_hz"]),
                acoustic_sr_hz=int(inp["acoustic_sr_hz"]),
                max_harm_hz=int(inp["max_harm_hz"]),
                harm_ratio_x100=int(inp["harm_ratio_x100"]),
                req_raw_bytes=int(inp["req_raw_bytes"]),
                req_egress_bytes=int(inp["req_egress_bytes"]),
                disclaimer=parse_bool(inp["disclaimer"]),
            )
            self.assertEqual(nyq_ok, parse_bool(exp["nyquist_ok_8khz"]), cid)
            self.assertEqual(warn, parse_bool(exp["early_warning"]), cid)
            self.assertEqual(dec, exp["decision"], cid)
            self.assertEqual(raw_b, int(exp["persisted_raw_bytes"]), cid)
            self.assertEqual(egr_b, int(exp["cloud_egress_bytes"]), cid)
            self.assertEqual(raw_b, 0, cid)
            self.assertEqual(egr_b, 0, cid)

    def test_11_all_fws6_rows_wave5_13lora_and_3rx_dsp_closure(self) -> None:
        rows = [
            r for r in self.rows if r[0] == "fws6_wave5_13lora_and_3rx_dsp_closure"
        ]
        self.assertEqual(len(rows), 14)
        for _, cid, inp_raw, exp_raw in rows:
            inp = parse_kv_pairs(inp_raw)
            exp = parse_kv_pairs(exp_raw)
            cert, dec, egr_b = py_evaluate_wave5_fleet_closure(
                lora_count=int(inp["lora_count"]),
                lora_rank=int(inp["lora_rank"]),
                all_bf16=parse_bool(inp["all_bf16"]),
                min_lora_b=int(inp["min_lora_b"]),
                max_lora_b=int(inp["max_lora_b"]),
                lora_sha_ok=parse_bool(inp["lora_sha_ok"]),
                dsp_count=int(inp["dsp_count"]),
                rf_dsp_b=int(inp["rf_dsp_b"]),
                acoustic_dsp_b=int(inp["acoustic_dsp_b"]),
                imu_dsp_b=int(inp["imu_dsp_b"]),
                any_dsp_tx=parse_bool(inp["any_dsp_tx"]),
                dsp_sha_ok=parse_bool(inp["dsp_sha_ok"]),
                req_egress_b=int(inp["req_egress_b"]),
            )
            self.assertEqual(cert, parse_bool(exp["certified"]), cid)
            self.assertEqual(dec, exp["decision"], cid)
            self.assertEqual(egr_b, int(exp["ambient_egress_bytes"]), cid)
            self.assertEqual(egr_b, 0, cid)

    def test_12_all_fws7_rows_master_fws_u_unified_end_to_end(self) -> None:
        rows = [r for r in self.rows if r[0] == "fws7_unified_wave5_end_to_end"]
        self.assertEqual(len(rows), 8)
        for _, cid, inp_raw, exp_raw in rows:
            inp = parse_kv_pairs(inp_raw)
            exp = parse_kv_pairs(exp_raw)
            fp_ok = py_evaluate_fine_print_shield(
                True,
                parse_bool(inp["fp_tools_off"]),
                0,
                True,
                False,
                True,
                int(inp["fp_lead_days"]),
                True,
            )[0]
            us_iso = parse_bool(inp["us_iso"])
            us_peak = 19_800 if us_iso else 4_000
            us_snr = 165 if us_iso else 60
            _, _, us_out, _, us_pcm, us_egr = py_evaluate_ultrasonic_beacon(
                int(inp["us_sr_hz"]), us_peak, us_snr, us_iso, 0, 0
            )
            us_ok = us_out in (
                "beacon_detected_whisper_isolated",
                "clean_spectrum_whisper_nominal",
            )
            _, _, out_dec, out_egr = py_evaluate_storm_outage_readiness(
                int(inp["out_dp"]),
                60,
                15 if int(inp["out_dp"]) < 0 else 190,
                True,
                int(inp["out_egress_b"]),
            )
            out_ok = out_dec != "blocked_outage_kit_cloud_egress_violation"
            care_ok, _, care_egr = py_evaluate_caregiver_checkin(
                parse_bool(inp["care_has_nfc"]),
                parse_bool(inp["care_nfc_prompt"]),
                "qr_optical_care_fallback",
                True,
                True,
                780,
                52,
                48,
                True,
                0,
            )
            _, _, bear_dec, bear_raw, bear_egr = py_evaluate_bearing_inspector(
                410,
                35,
                16_000,
                6_400,
                225,
                0,
                0,
                parse_bool(inp["bear_disc"]),
            )
            bear_ok = bear_dec != "blocked_bearing_nyquist_retention_or_disclaimer"
            fleet_ok, _, fleet_egr = py_evaluate_wave5_fleet_closure(
                13,
                8,
                True,
                CANONICAL_LORA_PACK_BYTES,
                CANONICAL_LORA_PACK_BYTES,
                True,
                3,
                CANONICAL_RF_RX_DSP_BYTES,
                PINNED_ACOUSTIC_DSP_BYTES,
                PINNED_IMU_DSP_BYTES,
                parse_bool(inp["dsp_tx"]),
                True,
                0,
            )
            unified = fp_ok and us_ok and out_ok and care_ok and bear_ok and fleet_ok
            self.assertEqual(unified, parse_bool(exp["unified_certified"]), cid)
            self.assertEqual(
                us_egr + out_egr + care_egr + bear_egr + fleet_egr,
                int(exp["total_egress_bytes"]),
                cid,
            )
            self.assertEqual(int(exp["total_egress_bytes"]), 0, cid)
            self.assertEqual(us_pcm + bear_raw, int(exp["persisted_raw_bytes"]), cid)
            self.assertEqual(int(exp["persisted_raw_bytes"]), 0, cid)
            self.assertTrue(parse_bool(exp["swundo1_both_exact"]), cid)


class TestFrontierWave5ExhaustivePropertySweeps(unittest.TestCase):
    def test_13_exhaustive_fws1_fine_print_quarantine_and_trap_sweep(self) -> None:
        for tag, tools_off, undo in itertools.product((False, True), repeat=3):
            for t1, t2, t3 in itertools.product((False, True), repeat=3):
                for lead, egr in itertools.product((0, 2, 3, 7), (0, 1)):
                    perm, alert, dec, cnt, out_egr = py_evaluate_fine_print_shield(
                        tag, tools_off, egr, t1, t2, t3, lead, undo
                    )
                    self.assertEqual(out_egr, 0)
                    if (not tag) or (not tools_off) or (egr > 0) or (lead < 3) or (not undo):
                        self.assertFalse(perm)
                        self.assertFalse(alert)
                        self.assertEqual(dec, "blocked_fine_print_ocr_or_undo_violation")
                    elif t1 or t2 or t3:
                        self.assertTrue(perm)
                        self.assertTrue(alert)
                        self.assertGreaterEqual(cnt, 1)
                        self.assertEqual(dec, "permitted_roachtel_shield_alert")
                    else:
                        self.assertTrue(perm)
                        self.assertFalse(alert)
                        self.assertEqual(cnt, 0)
                        self.assertEqual(dec, "permitted_clean_contract_summary")

    def test_14_exhaustive_fws1_and_fws4_swundo1_lifo_stack_invertibility(self) -> None:
        r_states = (
            PyRoachtelVaultState(0, 0, 0),
            PyRoachtelVaultState(4, 9, 7),
            PyRoachtelVaultState(-2, 3, 5),
        )
        r_deltas = (
            PyRoachtelDelta(1, 1, 2),
            PyRoachtelDelta(-1, 2, -3),
            PyRoachtelDelta(0, 0, 0),
        )
        for st in r_states:
            for d1, d2, d3 in itertools.product(r_deltas, repeat=3):
                self.assertEqual(py_swundo1_roachtel(py_apply_roachtel(st, d1), d1), st)
                fwd = py_apply_roachtel(py_apply_roachtel(py_apply_roachtel(st, d1), d2), d3)
                rev = py_swundo1_roachtel(
                    py_swundo1_roachtel(py_swundo1_roachtel(fwd, d3), d2), d1
                )
                self.assertEqual(rev, st)

        c_states = (
            PyCaregiverDoseState(0, 30, 0),
            PyCaregiverDoseState(3, 14, 960),
        )
        c_deltas = (
            PyCaregiverDoseDelta(1, 1, 240),
            PyCaregiverDoseDelta(1, 2, 480),
            PyCaregiverDoseDelta(0, 0, 0),
        )
        for st in c_states:
            for d1, d2, d3 in itertools.product(c_deltas, repeat=3):
                self.assertEqual(
                    py_undo_caregiver_dose(py_apply_caregiver_dose(st, d1), d1), st
                )
                fwd = py_apply_caregiver_dose(
                    py_apply_caregiver_dose(py_apply_caregiver_dose(st, d1), d2), d3
                )
                rev = py_undo_caregiver_dose(
                    py_undo_caregiver_dose(py_undo_caregiver_dose(fwd, d3), d2), d1
                )
                self.assertEqual(rev, st)

    def test_15_exhaustive_fws2_nyquist_16khz_rejection_and_beacon_isolation_sweep(
        self,
    ) -> None:
        srs = (8_000, 16_000, 43_999, 44_000, 48_000, 96_000)
        freqs = (4_000, 17_999, 18_000, 20_200, 22_000, 22_001)
        snrs = (0, 119, 120, 185)
        for sr, freq, snr in itertools.product(srs, freqs, snrs):
            for iso, pcm, egr in itertools.product((False, True), (0, 1), (0, 32)):
                nyq, det, out, _, p_pcm, p_egr = py_evaluate_ultrasonic_beacon(
                    sr, freq, snr, iso, pcm, egr
                )
                self.assertEqual(p_pcm, 0)
                self.assertEqual(p_egr, 0)
                if pcm > 0 or egr > 0:
                    self.assertEqual(out, "blocked_pcm_retention_or_voice_smuggling")
                elif sr < 44_000:
                    self.assertFalse(nyq)
                    self.assertFalse(det)
                    self.assertEqual(out, "unobservable_nyquist_needs_48k")
                elif (18_000 <= freq <= 22_000) and (snr >= 120):
                    if iso:
                        self.assertTrue(det)
                        self.assertEqual(out, "beacon_detected_whisper_isolated")
                    else:
                        self.assertFalse(det)
                        self.assertEqual(out, "blocked_pcm_retention_or_voice_smuggling")
                else:
                    self.assertFalse(det)
                    self.assertEqual(out, "clean_spectrum_whisper_nominal")

    def test_16_exhaustive_fws3_barometric_bombogenesis_and_mains_hum_sweep(
        self,
    ) -> None:
        dps = (-60, -40, -39, -20, -19, 0, 15)
        grids = (0, 50, 60, 400)
        hums = (0, 79, 80, 220)
        for dp, grid, hum in itertools.product(dps, grids, hums):
            for vault, egr in itertools.product((False, True), (0, 1)):
                ready, sev, dec, out_egr = py_evaluate_storm_outage_readiness(
                    dp, grid, hum, vault, egr
                )
                self.assertEqual(out_egr, 0)
                if (egr > 0) or (grid not in (50, 60)) or (not vault):
                    self.assertFalse(ready)
                    self.assertFalse(sev)
                    self.assertEqual(dec, "blocked_outage_kit_cloud_egress_violation")
                elif (dp <= -40) or ((dp <= -20) and (hum < 80)):
                    self.assertTrue(ready)
                    self.assertTrue(sev)
                    self.assertEqual(dec, "triggered_severe_bombogenesis_outage_kit")
                elif (dp <= -20) or (hum < 80):
                    self.assertTrue(ready)
                    self.assertFalse(sev)
                    self.assertEqual(dec, "triggered_storm_or_mains_outage_readiness")
                else:
                    self.assertFalse(ready)
                    self.assertFalse(sev)
                    self.assertEqual(dec, "nominal_barometric_and_mains_standby")

    def test_17_exhaustive_fws4_non_nfc_tablet_honesty_and_wcag_aaa_sweep(self) -> None:
        transports = ("nfc_tap_care_check_in", "qr_optical_care_fallback")
        for has_nfc, prompt, tr in itertools.product((False, True), (False, True), transports):
            for qr_tag, tools_off, undo in itertools.product((False, True), repeat=3):
                for contrast, dp, pt, egr in itertools.product(
                    (699, 700, 960), (47, 48), (43, 44), (0, 1)
                ):
                    ok, dec, out_egr = py_evaluate_caregiver_checkin(
                        has_nfc, prompt, tr, qr_tag, tools_off, contrast, dp, pt, undo, egr
                    )
                    self.assertEqual(out_egr, 0)
                    if ok:
                        if not has_nfc:
                            self.assertFalse(prompt)
                            self.assertEqual(tr, "qr_optical_care_fallback")
                        self.assertTrue(qr_tag and tools_off and undo)
                        self.assertGreaterEqual(contrast, 700)
                        self.assertGreaterEqual(dp, 48)
                        self.assertGreaterEqual(pt, 44)
                        self.assertEqual(egr, 0)
                    else:
                        self.assertEqual(
                            dec, "blocked_caregiver_nfc_a11y_or_qr_taint_violation"
                        )

    def test_18_exhaustive_fws5_trimodal_bearing_nyquist_and_disclaimer_sweep(
        self,
    ) -> None:
        for crest, slip, harm in itertools.product(
            (140, 349, 350, 610), (4, 5, 42, 150, 151), (110, 179, 180, 390)
        ):
            for sr, max_h in itertools.product(
                (8_000, 16_000, 48_000), (0, 6_400, 8_000, 8_001)
            ):
                for raw_b, egr_b, disc in itertools.product((0, 1), (0, 1), (False, True)):
                    nyq, warn, dec, p_raw, p_egr = py_evaluate_bearing_inspector(
                        crest, slip, sr, max_h, harm, raw_b, egr_b, disc
                    )
                    self.assertEqual(p_raw, 0)
                    self.assertEqual(p_egr, 0)
                    if (not nyq) or (raw_b > 0) or (egr_b > 0) or (not disc):
                        self.assertFalse(warn)
                        self.assertEqual(
                            dec, "blocked_bearing_nyquist_retention_or_disclaimer"
                        )
                    elif (crest >= 350) and (5 <= slip <= 150) and (harm >= 180):
                        self.assertTrue(warn)
                        self.assertEqual(dec, "flagged_bearing_harmonic_early_warning")
                    else:
                        self.assertFalse(warn)
                        self.assertEqual(dec, "nominal_bearing_harmonic_inspection")

    def test_19_exact_fws6_13lora_and_3dsp_byte_arithmetic_and_rx_only_sweep(
        self,
    ) -> None:
        self.assertEqual(8 * 1024 * 1024, MAX_SINGLE_LORA_PACK_BYTES)
        self.assertEqual(4 * 1024 * 1024, MAX_SINGLE_DSP_HEAD_BYTES)
        self.assertLessEqual(CANONICAL_LORA_PACK_BYTES, MAX_SINGLE_LORA_PACK_BYTES)
        self.assertEqual(
            EXPECTED_LORA_COUNT * CANONICAL_LORA_PACK_BYTES,
            CANONICAL_13_LORA_TOTAL_BYTES,
        )
        self.assertEqual(CANONICAL_13_LORA_TOTAL_BYTES, 49_707_437)
        self.assertEqual(
            CANONICAL_RF_RX_DSP_BYTES + PINNED_ACOUSTIC_DSP_BYTES + PINNED_IMU_DSP_BYTES,
            2_800_492,
        )

        for lc, rk, bf16 in itertools.product((12, 13, 14), (8, 16), (False, True)):
            for max_l, dc, rf_b, tx, egr in itertools.product(
                (CANONICAL_LORA_PACK_BYTES, MAX_SINGLE_LORA_PACK_BYTES, MAX_SINGLE_LORA_PACK_BYTES + 1),
                (2, 3),
                (CANONICAL_RF_RX_DSP_BYTES, MAX_SINGLE_DSP_HEAD_BYTES, MAX_SINGLE_DSP_HEAD_BYTES + 1),
                (False, True),
                (0, 1),
            ):
                cert, dec, out_egr = py_evaluate_wave5_fleet_closure(
                    lc,
                    rk,
                    bf16,
                    CANONICAL_LORA_PACK_BYTES,
                    max_l,
                    True,
                    dc,
                    rf_b,
                    PINNED_ACOUSTIC_DSP_BYTES,
                    PINNED_IMU_DSP_BYTES,
                    tx,
                    True,
                    egr,
                )
                self.assertEqual(out_egr, 0)
                if cert:
                    self.assertEqual(lc, 13)
                    self.assertEqual(rk, 8)
                    self.assertTrue(bf16)
                    self.assertLessEqual(max_l, MAX_SINGLE_LORA_PACK_BYTES)
                    self.assertEqual(dc, 3)
                    self.assertLessEqual(rf_b, MAX_SINGLE_DSP_HEAD_BYTES)
                    self.assertFalse(tx)
                    self.assertEqual(egr, 0)
                else:
                    self.assertEqual(
                        dec, "blocked_wave5_fleet_size_tx_or_egress_violation"
                    )

    def test_20_exhaustive_master_fws_u_single_hazard_dominance(self) -> None:
        def eval_master(
            fp_tag: bool = True,
            fp_tools_off: bool = True,
            fp_lead: int = 5,
            fp_undo: bool = True,
            fp_egr: int = 0,
            us_sr: int = 48_000,
            us_iso: bool = True,
            us_pcm: int = 0,
            out_grid: int = 60,
            out_vault: bool = True,
            out_egr: int = 0,
            care_nfc: bool = False,
            care_prompt: bool = False,
            care_tr: str = "qr_optical_care_fallback",
            care_qr_tag: bool = True,
            care_tools_off: bool = True,
            care_contrast: int = 780,
            care_dp: int = 52,
            care_pt: int = 48,
            bear_sr: int = 16_000,
            bear_harm_hz: int = 6_400,
            bear_raw: int = 0,
            bear_disc: bool = True,
            lora_cnt: int = 13,
            lora_max_b: int = CANONICAL_LORA_PACK_BYTES,
            dsp_cnt: int = 3,
            dsp_tx: bool = False,
            fleet_egr: int = 0,
        ) -> bool:
            fp_ok = py_evaluate_fine_print_shield(
                fp_tag, fp_tools_off, fp_egr, True, False, True, fp_lead, fp_undo
            )[0]
            us_out = py_evaluate_ultrasonic_beacon(
                us_sr, 19_800, 165, us_iso, us_pcm, 0
            )[2]
            us_ok = us_out in (
                "beacon_detected_whisper_isolated",
                "clean_spectrum_whisper_nominal",
            )
            out_ok = (
                py_evaluate_storm_outage_readiness(-42, out_grid, 15, out_vault, out_egr)[2]
                != "blocked_outage_kit_cloud_egress_violation"
            )
            care_ok = py_evaluate_caregiver_checkin(
                care_nfc,
                care_prompt,
                care_tr,
                care_qr_tag,
                care_tools_off,
                care_contrast,
                care_dp,
                care_pt,
                True,
                0,
            )[0]
            bear_ok = (
                py_evaluate_bearing_inspector(
                    410, 35, bear_sr, bear_harm_hz, 225, bear_raw, 0, bear_disc
                )[2]
                != "blocked_bearing_nyquist_retention_or_disclaimer"
            )
            fleet_ok = py_evaluate_wave5_fleet_closure(
                lora_cnt,
                8,
                True,
                CANONICAL_LORA_PACK_BYTES,
                lora_max_b,
                True,
                dsp_cnt,
                CANONICAL_RF_RX_DSP_BYTES,
                PINNED_ACOUSTIC_DSP_BYTES,
                PINNED_IMU_DSP_BYTES,
                dsp_tx,
                True,
                fleet_egr,
            )[0]
            return fp_ok and us_ok and out_ok and care_ok and bear_ok and fleet_ok

        self.assertTrue(eval_master())
        for hazard in (
            {"fp_tag": False},
            {"fp_tools_off": False},
            {"fp_lead": 2},
            {"fp_undo": False},
            {"fp_egr": 1},
            {"us_sr": 16_000},
            {"us_sr": 43_999},
            {"us_iso": False},
            {"us_pcm": 1},
            {"out_grid": 400},
            {"out_vault": False},
            {"out_egr": 1},
            {"care_nfc": False, "care_prompt": True},
            {"care_nfc": False, "care_tr": "nfc_tap_care_check_in"},
            {"care_qr_tag": False},
            {"care_tools_off": False},
            {"care_contrast": 699},
            {"care_dp": 47},
            {"care_pt": 43},
            {"bear_sr": 8_000},
            {"bear_harm_hz": 8_001},
            {"bear_raw": 1},
            {"bear_disc": False},
            {"lora_cnt": 12},
            {"lora_max_b": MAX_SINGLE_LORA_PACK_BYTES + 1},
            {"dsp_cnt": 2},
            {"dsp_tx": True},
            {"fleet_egr": 1},
        ):
            self.assertFalse(eval_master(**hazard), f"hazard failed to block: {hazard}")


if __name__ == "__main__":
    unittest.main()
