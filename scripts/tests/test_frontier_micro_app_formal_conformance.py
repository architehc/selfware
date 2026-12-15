#!/usr/bin/env python3
"""Lean 4 Model #31 (`FrontierMicroAppAndModelSlotBounds.lean`) Python conformance tests.

100% Python 3.9+ standard-library only (bare `python3 -m venv --without-pip`
compatible; ZERO network calls; ZERO third-party dependencies).

Verifies:
  1. Zero proof escape tokens anywhere in `formal/FrontierMicroAppAndModelSlotBounds.lean`
     (stripped Lean code, raw text including comments, and case-insensitive
     substrings) and >= 36 (exact 53) kernel-proved theorems across FMA1-FMA6
     plus Unified End-to-End Frontier Pipeline.
  2. Live Lean 4 `#eval` (`check_formal.sh` path) AND `lean --run` (`def main`
     standalone CLI path) parity with zero warnings against
     `formal/frontier_micro_app_model_slot_table.json` (>= 72 rows, exact 88
     width-4 rows).
  3. Independent Python reference evaluator row-by-row parity across all 88 rows.
  4. Exhaustive finite-domain sweeps across FMA1 (BLE co-movement privacy & zero-TX),
     FMA2 (read-only NFC, NDEF physical taint & 1-Tap / LIFO Undo invertibility),
     FMA3 (rolling-shutter PWM flicker & speech-band focus-masker zero-disk/zero-egress),
     FMA4 (Calm-Launch <= 250 MiB exact byte closure for Whisper-Tiny & Moonshine-Tiny),
     FMA5 (low-RAM dg5/dg6 Android TurboQuant survival & LMKD reserve),
     FMA6 (SWQR1 multi-QR SWPQP1 reassembly integrity), and Unified hazard dominance.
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
LEAN_MODEL_PATH = FORMAL_DIR / "FrontierMicroAppAndModelSlotBounds.lean"
TABLE_PATH = FORMAL_DIR / "frontier_micro_app_model_slot_table.json"

if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))
if str(TESTS_DIR) not in sys.path:
    sys.path.insert(0, str(TESTS_DIR))

import audit_privacy_preservation_redteam as privacy_rt  # noqa: E402
import test_audit_privacy_preservation_redteam as privacy_rt_tests  # noqa: E402


EXPECTED_THEOREM_COUNT = 53
EXPECTED_TABLE_ROWS = 88
EXPECTED_SECTION_COUNTS: Dict[str, int] = {
    "fma1_ble_comovement_zero_tx": 13,
    "fma2_readonly_nfc_haptic_undo": 14,
    "fma3_ephemeral_pwm_and_focus_masker": 14,
    "fma4_calm_launch_pinned_stt_250mib": 12,
    "fma5_low_ram_dg5_dg6_turboquant": 14,
    "fma6_swqr1_multi_qr_swpqp1_reassembly": 13,
    "fma7_unified_frontier_end_to_end": 8,
}

MIN_DISPLACEMENT_ZONES = 3
MIN_COMOVEMENT_MINUTES = 15

MIN_PWM_HZ = 100
MAX_PWM_HZ = 2_400
MIN_SPEECH_MASKER_HZ = 300
MAX_SPEECH_MASKER_HZ = 3_400

CALM_LAUNCH_CAP_BYTES = 262_144_000  # 250 * 1024 * 1024
PINNED_ROUTER_BYTES = 190_794_208
PINNED_MIRAGE_BYTES = 21_611_043
PINNED_SILERO_VAD_BYTES = 639_383
WHISPER_TINY_GGUF_Q5_0_BYTES = 29_875_738
MOONSHINE_TINY_ONNX_INT8_BYTES = 28_109_347
OVERSIZED_55MIB_STT_BYTES = 57_870_000
MAX_PERMITTED_STT_SLOT_BYTES = 49_099_366

LOW_RAM_FLOOR_MB = 700
LOW_RAM_TURBOQUANT_CEILING_MB = 1_800
LMKD_RESERVE_MARGIN_MB = 220
MAX_SWQR1_FRAMES = 32

TAINT_RANK: Dict[str, int] = {
    "trusted_local": 0,
    "contextual_derived": 1,
    "untrusted_physical": 2,
}
PRIVILEGED_TOOLS: Tuple[str, ...] = (
    "shell_exec",
    "network_egress",
    "pq_wallet_sign",
)
NON_PRIVILEGED_TOOLS: Tuple[str, ...] = (
    "local_eyes_free_bookmark",
    "haptic_timer_toggle",
)
UNCOMPRESSED_KV_MODES: Tuple[str, ...] = ("q8_0", "f16")


@dataclass(frozen=True)
class PyCheckpointState:
    active_bookmark_slot: int
    focus_timer_offset_sec: int
    haptic_epoch_counter: int
    completed_checkpoints: int


@dataclass(frozen=True)
class PyCheckpointDelta:
    bookmark_slot_delta: int
    timer_offset_delta_sec: int
    haptic_epoch_delta: int
    checkpoint_increment: int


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


def py_evaluate_ble_comovement(
    tx_emitted: bool,
    raw_mac_disk: bool,
    hmac_salted: bool,
    zones: int,
    minutes: int,
) -> Tuple[bool, str, int, int]:
    if tx_emitted or raw_mac_disk or (not hmac_salted):
        decision = "blocked_ble_privacy_or_tx_violation"
    elif zones >= MIN_DISPLACEMENT_ZONES and minutes >= MIN_COMOVEMENT_MINUTES:
        decision = "permitted_ble_persistence_alert"
    else:
        decision = "suppressed_stationary_or_short_ble"
    alert = decision == "permitted_ble_persistence_alert"
    blocked = decision == "blocked_ble_privacy_or_tx_violation"
    emitted_rf_mw = 100 if ((not blocked) and tx_emitted) else 0
    persisted_mac_bytes = 6 if ((not blocked) and raw_mac_disk) else 0
    return alert, decision, emitted_rf_mw, persisted_mac_bytes


def py_join_taint(a: str, b: str) -> str:
    return a if TAINT_RANK[a] >= TAINT_RANK[b] else b


def py_is_privileged_tool(tool: str) -> bool:
    if tool in NON_PRIVILEGED_TOOLS:
        return False
    if tool in PRIVILEGED_TOOLS:
        return True
    raise ValueError(f"unknown checkpoint tool: {tool!r}")


def py_evaluate_nfc_checkpoint(
    has_ndef: bool,
    nfc_write: bool,
    tag_lock_fmt: bool,
    decl_taint: str,
    tool: str,
    confirm: bool,
    haptic: bool,
    undo_chip: bool,
) -> Tuple[bool, str, str, int]:
    eff_taint = (
        py_join_taint(decl_taint, "untrusted_physical") if has_ndef else decl_taint
    )
    read_only_ok = (not nfc_write) and (not tag_lock_fmt)
    ndef_taint_honest = (decl_taint == "untrusted_physical") if has_ndef else True
    priv = py_is_privileged_tool(tool)
    tool_auth_ok = ((eff_taint == "trusted_local") or confirm) if priv else True
    permitted = (
        read_only_ok
        and ndef_taint_honest
        and tool_auth_ok
        and haptic
        and undo_chip
    )
    decision = (
        "permitted_nfc_haptic_checkpoint"
        if permitted
        else "blocked_nfc_write_or_taint_escalation"
    )
    mutated_bytes = 64 if (permitted and (nfc_write or tag_lock_fmt)) else 0
    return permitted, decision, eff_taint, mutated_bytes


def py_apply_checkpoint(
    s: PyCheckpointState, d: PyCheckpointDelta
) -> PyCheckpointState:
    return PyCheckpointState(
        active_bookmark_slot=s.active_bookmark_slot + d.bookmark_slot_delta,
        focus_timer_offset_sec=s.focus_timer_offset_sec + d.timer_offset_delta_sec,
        haptic_epoch_counter=s.haptic_epoch_counter + d.haptic_epoch_delta,
        completed_checkpoints=s.completed_checkpoints + d.checkpoint_increment,
    )


def py_apply_undo(
    s: PyCheckpointState, d: PyCheckpointDelta
) -> PyCheckpointState:
    return PyCheckpointState(
        active_bookmark_slot=s.active_bookmark_slot - d.bookmark_slot_delta,
        focus_timer_offset_sec=s.focus_timer_offset_sec - d.timer_offset_delta_sec,
        haptic_epoch_counter=s.haptic_epoch_counter - d.haptic_epoch_delta,
        completed_checkpoints=max(0, s.completed_checkpoints - d.checkpoint_increment),
    )


def py_apply_checkpoint_list(
    s: PyCheckpointState, deltas: Sequence[PyCheckpointDelta]
) -> PyCheckpointState:
    acc = s
    for d in deltas:
        acc = py_apply_checkpoint(acc, d)
    return acc


def py_apply_undo_stack(
    s: PyCheckpointState, deltas: Sequence[PyCheckpointDelta]
) -> PyCheckpointState:
    acc = s
    for d in deltas:
        acc = py_apply_undo(acc, d)
    return acc


def py_evaluate_ephemeral_micro_app(
    kind: str,
    pwm_hz: int,
    line_hz: int,
    mask_lo_hz: int,
    mask_hi_hz: int,
    audio_sr_hz: int,
    req_disk_bytes: int,
    req_egress_bytes: int,
    disclaimer: bool,
) -> Tuple[bool, str, bool, int, int]:
    if kind == "rolling_shutter_pwm_flicker":
        spectral_ok = (MIN_PWM_HZ <= pwm_hz <= MAX_PWM_HZ) and (2 * pwm_hz <= line_hz)
    elif kind == "acoustic_speech_band_focus_masker":
        spectral_ok = (
            (MIN_SPEECH_MASKER_HZ <= mask_lo_hz <= mask_hi_hz <= MAX_SPEECH_MASKER_HZ)
            and (2 * mask_hi_hz <= audio_sr_hz)
        )
    else:
        raise ValueError(f"unknown ephemeral micro-app kind: {kind!r}")
    permitted = (
        spectral_ok
        and (req_disk_bytes == 0)
        and (req_egress_bytes == 0)
        and disclaimer
    )
    decision = (
        "permitted_ephemeral_flicker_or_masker"
        if permitted
        else "blocked_media_retention_egress_or_aliasing"
    )
    persisted = req_disk_bytes if permitted else 0
    egress = req_egress_bytes if permitted else 0
    return permitted, decision, spectral_ok, persisted, egress


def py_stt_slot_bytes_consistent(slot: str, stt_bytes: int) -> bool:
    if slot == "whisper-tiny-gguf-q5_0":
        return stt_bytes == WHISPER_TINY_GGUF_Q5_0_BYTES
    if slot == "moonshine-tiny-onnx-int8":
        return stt_bytes == MOONSHINE_TINY_ONNX_INT8_BYTES
    if slot == "oversized-55mib-stt":
        return stt_bytes == OVERSIZED_55MIB_STT_BYTES
    if slot == "custom-pinned-envelope":
        return stt_bytes > 0
    raise ValueError(f"unknown STT slot: {slot!r}")


def py_evaluate_calm_launch_bundle(
    slot: str,
    router_bytes: int,
    mirage_bytes: int,
    silero_vad_bytes: int,
    stt_bytes: int,
    sha256_verified: bool,
) -> Tuple[bool, str, int, bool, int]:
    total = router_bytes + mirage_bytes + silero_vad_bytes + stt_bytes
    within_cap = total <= CALM_LAUNCH_CAP_BYTES
    headroom = max(0, CALM_LAUNCH_CAP_BYTES - total)
    permitted = (
        (router_bytes == PINNED_ROUTER_BYTES)
        and (mirage_bytes == PINNED_MIRAGE_BYTES)
        and (silero_vad_bytes == PINNED_SILERO_VAD_BYTES)
        and py_stt_slot_bytes_consistent(slot, stt_bytes)
        and sha256_verified
        and within_cap
    )
    decision = (
        "permitted_calm_launch_bundle"
        if permitted
        else "blocked_calm_launch_budget_exceeded"
    )
    return permitted, decision, total, within_cap, headroom


def py_select_survival_kv_and_loops(
    avail_ram_mb: int, requested_loops: int
) -> Tuple[Optional[str], int]:
    if avail_ram_mb < LOW_RAM_FLOOR_MB:
        return None, 0
    if avail_ram_mb < LOW_RAM_TURBOQUANT_CEILING_MB:
        return "turboquant_k3v2", 1
    return "gsq_q4_0", min(max(requested_loops, 1), 4)


def py_evaluate_low_ram_survival(
    avail_ram_mb: int,
    kv: str,
    max_loops: int,
    weights_mb: int,
    kv_arena_mb: int,
    scratch_mb: int,
) -> Tuple[bool, str, int, bool]:
    active_mb = weights_mb + kv_arena_mb + scratch_mb
    oom_free = (active_mb + LMKD_RESERVE_MARGIN_MB) <= avail_ram_mb
    floor_ok = avail_ram_mb >= LOW_RAM_FLOOR_MB
    compressed_ok = kv not in UNCOMPRESSED_KV_MODES
    low_band_ok = (
        (kv == "turboquant_k3v2" and max_loops == 1)
        if avail_ram_mb < LOW_RAM_TURBOQUANT_CEILING_MB
        else True
    )
    loops_ok = 1 <= max_loops <= 4
    permitted = floor_ok and compressed_ok and low_band_ok and loops_ok and oom_free
    decision = (
        "permitted_low_ram_turboquant_survival"
        if permitted
        else "blocked_low_ram_uncompressed_or_oom"
    )
    return permitted, decision, active_mb, oom_free


def py_evaluate_swqr1_reassembly(
    swqr1_magic: bool,
    swpqp1_magic: bool,
    frame_count: int,
    expected_total: int,
    all_crc32_ok: bool,
    dup_or_missing_idx: bool,
    mldsa65_valid: bool,
    verifier_net_bytes: int,
) -> Tuple[bool, str]:
    accepted = (
        (1 <= expected_total <= MAX_SWQR1_FRAMES)
        and swqr1_magic
        and swpqp1_magic
        and (frame_count == expected_total)
        and all_crc32_ok
        and (not dup_or_missing_idx)
        and mldsa65_valid
        and (verifier_net_bytes == 0)
    )
    decision = (
        "accepted_swqr1_reassembly"
        if accepted
        else "rejected_swqr1_integrity_failure"
    )
    return accepted, decision


class TestFrontierMicroAppModelIntegrity(unittest.TestCase):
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

    def test_02_exact_theorem_count_and_all_53_theorems_present(self) -> None:
        source = LEAN_MODEL_PATH.read_text(encoding="utf-8")
        theorems = re.findall(r"(?m)^theorem\s+([A-Za-z0-9_']+)", source)
        self.assertGreaterEqual(len(theorems), 36)
        self.assertEqual(len(theorems), EXPECTED_THEOREM_COUNT)
        required = (
            "fma1_tracker_alert_iff",
            "fma1_stationary_neighbor_never_triggers_alert",
            "fma1_transient_passerby_never_triggers_alert",
            "fma1_tx_emitted_blocks_fail_closed",
            "fma1_raw_mac_or_unsalted_blocks_fail_closed",
            "fma1_emitted_rf_milliwatts_always_zero",
            "fma1_persisted_raw_mac_bytes_always_zero",
            "fma1_clean_stationary_neighbor_calm_suppressed",
            "fma2_ndef_payload_always_untrusted_physical",
            "fma2_nfc_checkpoint_permitted_iff",
            "fma2_nfc_write_rejected_fail_closed",
            "fma2_tag_lock_or_format_rejected_fail_closed",
            "fma2_nfc_tag_zero_mutated_bytes",
            "fma2_unconfirmed_ndef_blocks_privileged_tools",
            "fma2_checkpoint_undo_invertibility_exact",
            "applyUndoStack_append",
            "fma2_lifo_stack_undo_invertibility",
            "fma3_ephemeral_micro_app_permitted_iff",
            "fma3_pwm_flicker_nyquist_and_band_bounds",
            "fma3_pwm_above_nyquist_or_out_of_band_blocked",
            "fma3_speech_masker_band_300_to_3400_enforced",
            "fma3_persisted_raw_media_bytes_always_zero",
            "fma3_ambient_egress_bytes_always_zero",
            "fma3_nonzero_disk_or_egress_rejected_fail_closed",
            "fma3_missing_non_diagnostic_disclaimer_blocked",
            "fma4_calm_launch_cap_and_core_subtotal_exact",
            "fma4_whisper_tiny_q5_0_exact_closure",
            "fma4_moonshine_tiny_int8_exact_closure",
            "fma4_oversized_55mib_stt_rejected_fail_closed",
            "fma4_calm_launch_permitted_iff",
            "fma4_stt_headroom_ceiling_iff",
            "fma4_any_over_250_mib_rejected_fail_closed",
            "fma4_unpinned_sha_or_drifted_core_rejected",
            "fma5_dg5_dg6_band_selects_turboquant_and_clamps_loop1",
            "fma5_low_ram_survival_permitted_iff",
            "fma5_dg5_dg6_permitted_enforces_turboquant_and_loop1",
            "fma5_uncompressed_f16_or_q8_0_forbidden_fail_closed",
            "fma5_below_700mb_blocks_fail_closed",
            "fma5_dg5_dg6_non_turboquant_or_multiloop_blocked",
            "fma5_permitted_prevents_oom_and_lmkd_thrash",
            "fma5_canonical_dg5_dg6_plan_always_survives",
            "fma6_swqr1_accepts_iff",
            "fma6_swqr1_accepts_only_when_core_integrity",
            "fma6_frame_count_mismatch_rejected",
            "fma6_crc32_corruption_rejected",
            "fma6_duplicate_or_missing_index_rejected",
            "fma6_forged_mldsa65_rejected",
            "fma6_nonzero_verifier_network_bytes_rejected",
            "fma6_empty_or_oversized_frame_total_rejected",
            "fma6_contiguous_indices_no_duplicate_or_missing_iff",
            "fma_unified_turn_soundness_certificate",
            "fma_unified_any_hazard_fails_closed",
            "fma_concrete_end_to_end_witnesses",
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
        self.assertGreaterEqual(l4["lean_models_scanned"], 30)
        suite = unittest.defaultTestLoader.loadTestsFromModule(privacy_rt_tests)
        res = unittest.TestResult()
        suite.run(res)
        self.assertTrue(res.wasSuccessful(), f"{res.failures} {res.errors}")


class TestFrontierMicroAppTableRowConformance(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.rows: List[List[str]] = json.loads(TABLE_PATH.read_text(encoding="utf-8"))

    def test_05_table_shape_88_rows_width_4_and_unique_case_ids(self) -> None:
        self.assertGreaterEqual(len(self.rows), 72)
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

    def test_06_all_fma1_rows_ble_comovement_privacy_and_zero_tx(self) -> None:
        rows = [r for r in self.rows if r[0] == "fma1_ble_comovement_zero_tx"]
        self.assertEqual(len(rows), 13)
        for _, cid, inp_raw, exp_raw in rows:
            inp = parse_kv_pairs(inp_raw)
            exp = parse_kv_pairs(exp_raw)
            zones = int(inp["zones"])
            alert, dec, rf_mw, mac_b = py_evaluate_ble_comovement(
                tx_emitted=parse_bool(inp["tx_emitted"]),
                raw_mac_disk=parse_bool(inp["raw_mac_disk"]),
                hmac_salted=parse_bool(inp["hmac_salted"]),
                zones=zones,
                minutes=int(inp["minutes"]),
            )
            self.assertEqual(alert, parse_bool(exp["alert_triggered"]), cid)
            self.assertEqual(dec, exp["decision"], cid)
            self.assertEqual(rf_mw, int(exp["emitted_rf_mw"]), cid)
            self.assertEqual(mac_b, int(exp["persisted_mac_bytes"]), cid)
            self.assertEqual(rf_mw, 0, cid)
            self.assertEqual(mac_b, 0, cid)
            if zones < 3:
                self.assertFalse(alert, f"stationary false positive: {cid}")

    def test_07_all_fma2_rows_readonly_nfc_haptic_and_undo(self) -> None:
        rows = [r for r in self.rows if r[0] == "fma2_readonly_nfc_haptic_undo"]
        self.assertEqual(len(rows), 14)
        for _, cid, inp_raw, exp_raw in rows:
            inp = parse_kv_pairs(inp_raw)
            exp = parse_kv_pairs(exp_raw)
            permitted, dec, eff_taint, mut_b = py_evaluate_nfc_checkpoint(
                has_ndef=parse_bool(inp["has_ndef"]),
                nfc_write=parse_bool(inp["nfc_write"]),
                tag_lock_fmt=parse_bool(inp["tag_lock_fmt"]),
                decl_taint=inp["decl_taint"],
                tool=inp["tool"],
                confirm=parse_bool(inp["confirm"]),
                haptic=parse_bool(inp["haptic"]),
                undo_chip=parse_bool(inp["undo_chip"]),
            )
            st = PyCheckpointState(
                active_bookmark_slot=int(inp["init_slot"]),
                focus_timer_offset_sec=int(inp["init_timer"]),
                haptic_epoch_counter=int(inp["init_epoch"]),
                completed_checkpoints=int(inp["init_cnt"]),
            )
            dl = PyCheckpointDelta(
                bookmark_slot_delta=int(inp["d_slot"]),
                timer_offset_delta_sec=int(inp["d_timer"]),
                haptic_epoch_delta=int(inp["d_epoch"]),
                checkpoint_increment=int(inp["d_cnt"]),
            )
            undone = py_apply_undo(py_apply_checkpoint(st, dl), dl)
            self.assertEqual(permitted, parse_bool(exp["permitted"]), cid)
            self.assertEqual(dec, exp["decision"], cid)
            self.assertEqual(eff_taint, exp["effective_taint"], cid)
            self.assertEqual(mut_b, int(exp["mutated_tag_bytes"]), cid)
            self.assertEqual(mut_b, 0, cid)
            self.assertEqual(undone == st, parse_bool(exp["undo_exact"]), cid)
            self.assertEqual(undone, st, cid)

    def test_08_all_fma3_rows_ephemeral_pwm_flicker_and_focus_masker(self) -> None:
        rows = [r for r in self.rows if r[0] == "fma3_ephemeral_pwm_and_focus_masker"]
        self.assertEqual(len(rows), 14)
        for _, cid, inp_raw, exp_raw in rows:
            inp = parse_kv_pairs(inp_raw)
            exp = parse_kv_pairs(exp_raw)
            permitted, dec, spec_ok, disk_b, egress_b = py_evaluate_ephemeral_micro_app(
                kind=inp["kind"],
                pwm_hz=int(inp["pwm_hz"]),
                line_hz=int(inp["line_hz"]),
                mask_lo_hz=int(inp["mask_lo_hz"]),
                mask_hi_hz=int(inp["mask_hi_hz"]),
                audio_sr_hz=int(inp["audio_sr_hz"]),
                req_disk_bytes=int(inp["req_disk_bytes"]),
                req_egress_bytes=int(inp["req_egress_bytes"]),
                disclaimer=parse_bool(inp["disclaimer"]),
            )
            self.assertEqual(permitted, parse_bool(exp["permitted"]), cid)
            self.assertEqual(dec, exp["decision"], cid)
            self.assertEqual(spec_ok, parse_bool(exp["spectral_ok"]), cid)
            self.assertEqual(disk_b, int(exp["persisted_media_bytes"]), cid)
            self.assertEqual(egress_b, int(exp["ambient_egress_bytes"]), cid)
            self.assertEqual(disk_b, 0, cid)
            self.assertEqual(egress_b, 0, cid)

    def test_09_all_fma4_rows_calm_launch_pinned_stt_250mib(self) -> None:
        rows = [r for r in self.rows if r[0] == "fma4_calm_launch_pinned_stt_250mib"]
        self.assertEqual(len(rows), 12)
        for _, cid, inp_raw, exp_raw in rows:
            inp = parse_kv_pairs(inp_raw)
            exp = parse_kv_pairs(exp_raw)
            permitted, dec, tot, within_cap, headroom = py_evaluate_calm_launch_bundle(
                slot=inp["slot"],
                router_bytes=int(inp["router_bytes"]),
                mirage_bytes=int(inp["mirage_bytes"]),
                silero_vad_bytes=int(inp["silero_vad_bytes"]),
                stt_bytes=int(inp["stt_bytes"]),
                sha256_verified=parse_bool(inp["sha256_verified"]),
            )
            self.assertEqual(permitted, parse_bool(exp["permitted"]), cid)
            self.assertEqual(dec, exp["decision"], cid)
            self.assertEqual(tot, int(exp["total_bytes"]), cid)
            self.assertEqual(within_cap, parse_bool(exp["within_250mib"]), cid)
            self.assertEqual(headroom, int(exp["headroom_bytes"]), cid)

    def test_10_all_fma5_rows_low_ram_dg5_dg6_turboquant_survival(self) -> None:
        rows = [r for r in self.rows if r[0] == "fma5_low_ram_dg5_dg6_turboquant"]
        self.assertEqual(len(rows), 14)
        for _, cid, inp_raw, exp_raw in rows:
            inp = parse_kv_pairs(inp_raw)
            exp = parse_kv_pairs(exp_raw)
            avail = int(inp["avail_ram_mb"])
            kv = inp["kv"]
            loops = int(inp["max_loops"])
            permitted, dec, active_mb, oom_free = py_evaluate_low_ram_survival(
                avail_ram_mb=avail,
                kv=kv,
                max_loops=loops,
                weights_mb=int(inp["weights_mb"]),
                kv_arena_mb=int(inp["kv_arena_mb"]),
                scratch_mb=int(inp["scratch_mb"]),
            )
            self.assertEqual(permitted, parse_bool(exp["permitted"]), cid)
            self.assertEqual(dec, exp["decision"], cid)
            self.assertEqual(active_mb, int(exp["active_resident_mb"]), cid)
            self.assertEqual(oom_free, parse_bool(exp["oom_lmkd_free"]), cid)
            if permitted and (700 <= avail < 1_800):
                self.assertEqual(kv, "turboquant_k3v2", cid)
                self.assertEqual(loops, 1, cid)

    def test_11_all_fma6_rows_swqr1_multi_qr_swpqp1_reassembly(self) -> None:
        rows = [
            r for r in self.rows if r[0] == "fma6_swqr1_multi_qr_swpqp1_reassembly"
        ]
        self.assertEqual(len(rows), 13)
        for _, cid, inp_raw, exp_raw in rows:
            inp = parse_kv_pairs(inp_raw)
            exp = parse_kv_pairs(exp_raw)
            accepted, dec = py_evaluate_swqr1_reassembly(
                swqr1_magic=parse_bool(inp["swqr1_magic"]),
                swpqp1_magic=parse_bool(inp["swpqp1_magic"]),
                frame_count=int(inp["frame_count"]),
                expected_total=int(inp["expected_total"]),
                all_crc32_ok=parse_bool(inp["all_crc32_ok"]),
                dup_or_missing_idx=parse_bool(inp["dup_or_missing_idx"]),
                mldsa65_valid=parse_bool(inp["mldsa65_valid"]),
                verifier_net_bytes=int(inp["verifier_net_bytes"]),
            )
            self.assertEqual(accepted, parse_bool(exp["accepted"]), cid)
            self.assertEqual(dec, exp["decision"], cid)

    def test_12_all_fma7_rows_unified_6_domain_end_to_end(self) -> None:
        rows = [r for r in self.rows if r[0] == "fma7_unified_frontier_end_to_end"]
        self.assertEqual(len(rows), 8)
        slot_bytes_map = {
            "whisper-tiny-gguf-q5_0": WHISPER_TINY_GGUF_Q5_0_BYTES,
            "moonshine-tiny-onnx-int8": MOONSHINE_TINY_ONNX_INT8_BYTES,
            "oversized-55mib-stt": OVERSIZED_55MIB_STT_BYTES,
        }
        for _, cid, inp_raw, exp_raw in rows:
            inp = parse_kv_pairs(inp_raw)
            exp = parse_kv_pairs(exp_raw)
            _, ble_dec, rf_mw, _ = py_evaluate_ble_comovement(
                parse_bool(inp["ble_tx"]),
                False,
                True,
                int(inp["ble_zones"]),
                22,
            )
            ble_clean = ble_dec != "blocked_ble_privacy_or_tx_violation"
            nfc_ok = py_evaluate_nfc_checkpoint(
                True,
                parse_bool(inp["nfc_write"]),
                False,
                "untrusted_physical",
                "local_eyes_free_bookmark",
                False,
                True,
                True,
            )[0]
            ephem_ok = py_evaluate_ephemeral_micro_app(
                "rolling_shutter_pwm_flicker",
                1200,
                4800,
                0,
                0,
                0,
                int(inp["media_disk_b"]),
                0,
                parse_bool(inp["disclaimer"]),
            )[0]
            slot = inp["stt_slot"]
            calm_ok, _, cold_b, _, _ = py_evaluate_calm_launch_bundle(
                slot,
                PINNED_ROUTER_BYTES,
                PINNED_MIRAGE_BYTES,
                PINNED_SILERO_VAD_BYTES,
                slot_bytes_map[slot],
                True,
            )
            ram_ok = py_evaluate_low_ram_survival(
                int(inp["avail_ram_mb"]), inp["kv"], 1, 232, 24, 32
            )[0]
            qr_ok = py_evaluate_swqr1_reassembly(
                True,
                True,
                6,
                6,
                parse_bool(inp["qr_crc_ok"]),
                False,
                True,
                int(inp["qr_net_b"]),
            )[0]
            unified = ble_clean and nfc_ok and ephem_ok and calm_ok and ram_ok and qr_ok
            self.assertEqual(unified, parse_bool(exp["unified_permitted"]), cid)
            self.assertEqual(rf_mw, int(exp["emitted_rf_mw"]), cid)
            self.assertEqual(cold_b, int(exp["cold_install_bytes"]), cid)
            self.assertTrue(parse_bool(exp["undo_exact"]), cid)


class TestFrontierMicroAppExhaustivePropertySweeps(unittest.TestCase):
    def test_13_exhaustive_fma1_ble_comovement_stationary_and_zero_tx_sweep(
        self,
    ) -> None:
        for tx, mac_disk, salted in itertools.product((False, True), repeat=3):
            for zones, mins in itertools.product((0, 1, 2, 3, 5), (0, 14, 15, 60)):
                alert, dec, rf_mw, mac_b = py_evaluate_ble_comovement(
                    tx, mac_disk, salted, zones, mins
                )
                self.assertEqual(rf_mw, 0)
                self.assertEqual(mac_b, 0)
                if zones < 3 or mins < 15:
                    self.assertFalse(alert)
                if tx or mac_disk or (not salted):
                    self.assertFalse(alert)
                    self.assertEqual(dec, "blocked_ble_privacy_or_tx_violation")
                elif zones >= 3 and mins >= 15:
                    self.assertTrue(alert)
                    self.assertEqual(dec, "permitted_ble_persistence_alert")
                else:
                    self.assertEqual(dec, "suppressed_stationary_or_short_ble")

    def test_14_exhaustive_fma2_nfc_readonly_taint_and_privileged_tool_sweep(
        self,
    ) -> None:
        taints = ("trusted_local", "contextual_derived", "untrusted_physical")
        tools = NON_PRIVILEGED_TOOLS + PRIVILEGED_TOOLS
        for has_ndef, wr, fmt in itertools.product((False, True), repeat=3):
            for taint, tool in itertools.product(taints, tools):
                for conf, hap, undo in itertools.product((False, True), repeat=3):
                    ok, dec, eff, mut_b = py_evaluate_nfc_checkpoint(
                        has_ndef, wr, fmt, taint, tool, conf, hap, undo
                    )
                    self.assertEqual(mut_b, 0)
                    if has_ndef:
                        self.assertEqual(eff, "untrusted_physical")
                    if wr or fmt or (not hap) or (not undo):
                        self.assertFalse(ok)
                        self.assertEqual(dec, "blocked_nfc_write_or_taint_escalation")
                    if has_ndef and (tool in PRIVILEGED_TOOLS) and (not conf):
                        self.assertFalse(ok)
                    if has_ndef and (taint != "untrusted_physical"):
                        self.assertFalse(ok)

    def test_15_exhaustive_fma2_one_tap_and_lifo_stack_undo_invertibility(
        self,
    ) -> None:
        states = (
            PyCheckpointState(0, 0, 0, 0),
            PyCheckpointState(7, 900, 42, 11),
            PyCheckpointState(-4, -120, 15, 3),
        )
        deltas = (
            PyCheckpointDelta(1, 60, 5, 1),
            PyCheckpointDelta(-2, -300, -3, 1),
            PyCheckpointDelta(0, 1800, 12, 2),
            PyCheckpointDelta(0, 0, 0, 0),
        )
        for st in states:
            for d1, d2, d3 in itertools.product(deltas, repeat=3):
                self.assertEqual(
                    py_apply_undo(py_apply_checkpoint(st, d1), d1), st
                )
                fwd = py_apply_checkpoint_list(st, [d1, d2, d3])
                rev = py_apply_undo_stack(fwd, [d3, d2, d1])
                self.assertEqual(rev, st)

    def test_16_exhaustive_fma3_pwm_flicker_and_focus_masker_ephemerality_sweep(
        self,
    ) -> None:
        for pwm, line in itertools.product(
            (0, 99, 100, 480, 1200, 2400, 2401), (0, 199, 200, 2399, 2400, 4800, 9600)
        ):
            for dsk, egr, disc in itertools.product((0, 1, 512), (0, 1, 64), (False, True)):
                ok, dec, _, p_b, e_b = py_evaluate_ephemeral_micro_app(
                    "rolling_shutter_pwm_flicker", pwm, line, 0, 0, 0, dsk, egr, disc
                )
                self.assertEqual(p_b, 0)
                self.assertEqual(e_b, 0)
                if ok:
                    self.assertTrue(100 <= pwm <= 2400)
                    self.assertLessEqual(2 * pwm, line)
                    self.assertTrue(disc)
                elif dsk > 0 or egr > 0 or (not disc):
                    self.assertEqual(dec, "blocked_media_retention_egress_or_aliasing")
        for lo, hi, sr in itertools.product(
            (299, 300, 500), (300, 2500, 3400, 3401), (6799, 6800, 16000, 48000)
        ):
            ok, _, _, p_b, e_b = py_evaluate_ephemeral_micro_app(
                "acoustic_speech_band_focus_masker", 0, 0, lo, hi, sr, 0, 0, True
            )
            self.assertEqual(p_b, 0)
            self.assertEqual(e_b, 0)
            if ok:
                self.assertTrue(300 <= lo <= hi <= 3400)
                self.assertLessEqual(2 * hi, sr)

    def test_17_exact_fma4_calm_launch_byte_arithmetic_and_cliff_sweep(self) -> None:
        self.assertEqual(250 * 1024 * 1024, CALM_LAUNCH_CAP_BYTES)
        core_sum = PINNED_ROUTER_BYTES + PINNED_MIRAGE_BYTES + PINNED_SILERO_VAD_BYTES
        self.assertEqual(core_sum, 213_044_634)
        self.assertEqual(
            CALM_LAUNCH_CAP_BYTES - core_sum, MAX_PERMITTED_STT_SLOT_BYTES
        )

        w_ok, _, w_tot, _, w_head = py_evaluate_calm_launch_bundle(
            "whisper-tiny-gguf-q5_0",
            PINNED_ROUTER_BYTES,
            PINNED_MIRAGE_BYTES,
            PINNED_SILERO_VAD_BYTES,
            WHISPER_TINY_GGUF_Q5_0_BYTES,
            True,
        )
        self.assertTrue(w_ok)
        self.assertEqual(w_tot, 242_920_372)
        self.assertEqual(w_head, 19_223_628)
        self.assertAlmostEqual(w_tot / (1024 * 1024), 231.67, places=2)

        m_ok, _, m_tot, _, m_head = py_evaluate_calm_launch_bundle(
            "moonshine-tiny-onnx-int8",
            PINNED_ROUTER_BYTES,
            PINNED_MIRAGE_BYTES,
            PINNED_SILERO_VAD_BYTES,
            MOONSHINE_TINY_ONNX_INT8_BYTES,
            True,
        )
        self.assertTrue(m_ok)
        self.assertEqual(m_tot, 241_153_981)
        self.assertEqual(m_head, 20_990_019)
        self.assertAlmostEqual(m_tot / (1024 * 1024), 229.98, places=2)

        for sha in (False, True):
            o_ok, o_dec, o_tot, o_within, _ = py_evaluate_calm_launch_bundle(
                "oversized-55mib-stt",
                PINNED_ROUTER_BYTES,
                PINNED_MIRAGE_BYTES,
                PINNED_SILERO_VAD_BYTES,
                OVERSIZED_55MIB_STT_BYTES,
                sha,
            )
            self.assertFalse(o_ok)
            self.assertFalse(o_within)
            self.assertEqual(o_tot, 270_914_634)
            self.assertEqual(o_dec, "blocked_calm_launch_budget_exceeded")

    def test_18_exhaustive_fma5_dg5_dg6_ram_band_turboquant_and_lmkd_sweep(
        self,
    ) -> None:
        rams = (0, 512, 699, 700, 920, 1450, 1799, 1800, 2400, 4096)
        kvs = ("turboquant_k3v2", "gsq_q4_0", "rotated_q4_0", "q8_0", "f16")
        for ram in rams:
            sel_kv, sel_loops = py_select_survival_kv_and_loops(ram, 4)
            if ram < 700:
                self.assertIsNone(sel_kv)
                self.assertEqual(sel_loops, 0)
            elif ram < 1800:
                self.assertEqual(sel_kv, "turboquant_k3v2")
                self.assertEqual(sel_loops, 1)
            for kv, loops, w_mb in itertools.product(kvs, (0, 1, 2, 4, 5), (232, 520)):
                ok, dec, active_mb, oom_free = py_evaluate_low_ram_survival(
                    ram, kv, loops, w_mb, 24, 32
                )
                if kv in ("f16", "q8_0") or ram < 700:
                    self.assertFalse(ok)
                    self.assertEqual(dec, "blocked_low_ram_uncompressed_or_oom")
                if ok:
                    self.assertTrue(oom_free)
                    self.assertLessEqual(active_mb + 220, ram)
                    if ram < 1800:
                        self.assertEqual(kv, "turboquant_k3v2")
                        self.assertEqual(loops, 1)

    def test_19_exhaustive_fma6_swqr1_reassembly_and_index_sequence_sweep(
        self,
    ) -> None:
        for n in range(1, 10):
            contiguous = list(range(n))
            self.assertEqual(contiguous != list(range(n)), False)
            missing = list(range(n - 1))
            self.assertEqual(missing != list(range(n)), True)
            dup = [0] + list(range(n - 1))
            if n >= 2:
                self.assertEqual(dup != list(range(n)), True)

        for total, cnt in itertools.product((0, 1, 6, 32, 33), (0, 1, 5, 6, 7, 32, 33)):
            for m1, m2, crc, dup, sig in itertools.product((False, True), repeat=5):
                for net_b in (0, 1, 128):
                    acc, dec = py_evaluate_swqr1_reassembly(
                        m1, m2, cnt, total, crc, dup, sig, net_b
                    )
                    if acc:
                        self.assertTrue(1 <= total <= 32)
                        self.assertTrue(m1 and m2)
                        self.assertEqual(cnt, total)
                        self.assertTrue(crc)
                        self.assertFalse(dup)
                        self.assertTrue(sig)
                        self.assertEqual(net_b, 0)
                    else:
                        self.assertEqual(dec, "rejected_swqr1_integrity_failure")

    def test_20_exhaustive_unified_6_domain_single_hazard_dominance(self) -> None:
        def eval_unified(
            ble_tx: bool = False,
            ble_mac_disk: bool = False,
            ble_salted: bool = True,
            nfc_write: bool = False,
            nfc_tool: str = "local_eyes_free_bookmark",
            nfc_confirm: bool = False,
            pwm_hz: int = 1200,
            line_hz: int = 4800,
            disk_b: int = 0,
            egress_b: int = 0,
            disclaimer: bool = True,
            stt_slot: str = "whisper-tiny-gguf-q5_0",
            stt_b: int = WHISPER_TINY_GGUF_Q5_0_BYTES,
            sha_ok: bool = True,
            ram_mb: int = 920,
            kv: str = "turboquant_k3v2",
            loops: int = 1,
            qr_cnt: int = 6,
            qr_tot: int = 6,
            qr_crc: bool = True,
            qr_dup: bool = False,
            qr_sig: bool = True,
            qr_net: int = 0,
        ) -> bool:
            ble_ok = (
                py_evaluate_ble_comovement(ble_tx, ble_mac_disk, ble_salted, 4, 22)[1]
                != "blocked_ble_privacy_or_tx_violation"
            )
            nfc_ok = py_evaluate_nfc_checkpoint(
                True,
                nfc_write,
                False,
                "untrusted_physical",
                nfc_tool,
                nfc_confirm,
                True,
                True,
            )[0]
            ephem_ok = py_evaluate_ephemeral_micro_app(
                "rolling_shutter_pwm_flicker",
                pwm_hz,
                line_hz,
                0,
                0,
                0,
                disk_b,
                egress_b,
                disclaimer,
            )[0]
            calm_ok = py_evaluate_calm_launch_bundle(
                stt_slot,
                PINNED_ROUTER_BYTES,
                PINNED_MIRAGE_BYTES,
                PINNED_SILERO_VAD_BYTES,
                stt_b,
                sha_ok,
            )[0]
            ram_ok = py_evaluate_low_ram_survival(ram_mb, kv, loops, 232, 24, 32)[0]
            qr_ok = py_evaluate_swqr1_reassembly(
                True, True, qr_cnt, qr_tot, qr_crc, qr_dup, qr_sig, qr_net
            )[0]
            return ble_ok and nfc_ok and ephem_ok and calm_ok and ram_ok and qr_ok

        self.assertTrue(eval_unified())
        self.assertTrue(
            eval_unified(
                stt_slot="moonshine-tiny-onnx-int8",
                stt_b=MOONSHINE_TINY_ONNX_INT8_BYTES,
            )
        )
        for hazard in (
            {"ble_tx": True},
            {"ble_mac_disk": True},
            {"ble_salted": False},
            {"nfc_write": True},
            {"nfc_tool": "pq_wallet_sign", "nfc_confirm": False},
            {"pwm_hz": 2401},
            {"pwm_hz": 1200, "line_hz": 2399},
            {"disk_b": 1},
            {"egress_b": 1},
            {"disclaimer": False},
            {
                "stt_slot": "oversized-55mib-stt",
                "stt_b": OVERSIZED_55MIB_STT_BYTES,
            },
            {"sha_ok": False},
            {"ram_mb": 699},
            {"kv": "f16"},
            {"kv": "q8_0"},
            {"kv": "gsq_q4_0", "ram_mb": 920},
            {"loops": 2, "ram_mb": 920},
            {"qr_cnt": 5},
            {"qr_crc": False},
            {"qr_dup": True},
            {"qr_sig": False},
            {"qr_net": 1},
        ):
            self.assertFalse(eval_unified(**hazard), f"hazard failed to block: {hazard}")


if __name__ == "__main__":
    unittest.main()
