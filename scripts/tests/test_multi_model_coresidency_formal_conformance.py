#!/usr/bin/env python3
"""Lean 4 Model #34 (`MultiModelCoResidencyAndSoupBounds.lean`) Python conformance tests.

100% Python 3.9+ standard-library only (bare `python3 -m venv --without-pip`
compatible; ZERO network calls; ZERO third-party dependencies; ZERO f-string
backslashes).

Verifies:
  1. Zero proof escape tokens anywhere in `formal/MultiModelCoResidencyAndSoupBounds.lean`
     (stripped Lean code, raw text including comments, and case-insensitive
     substrings) and >= 56 (exact 65) kernel-proved theorems across MM1-MM6
     plus Master Theorem `MM_U`.
  2. Live Lean 4 `#eval` (`check_formal.sh` path) AND `lean --run --write`
     (`def main` CLI path) byte-for-byte parity with zero warnings against
     `formal/multi_model_coresidency_soup_table.json` (>= 92 rows, exact 96
     width-4 rows).
  3. Independent Python reference evaluator row-by-row parity across all 96 rows.
  4. Exhaustive finite-domain sweeps across:
     - MM1 (Calm-Launch <= 250 MiB + Verified ONNX DSP Co-Residency Exact Byte Closure)
     - MM2 (Dual-LLM Co-Residency vs Sequential Demand-Paging & DH2 4-Bit KV Gate)
     - MM3 (16-Pack Rank-8 LoRA Soup Orthogonality & v6 -> v7 Grammar Monotonicity)
     - MM4 (5-Stage Multimodal Quarantine Fence Preservation & Silero-VAD Silence Gate)
     - MM5 (Hardware Honesty on Non-NFC Tablets & < 48 kHz Nyquist Audio)
     - MM6 (prefers-reduced-motion & Thermal Kinetic Wait-Screen Determinism)
     - MM_U (Master 6-Domain Soundness & Single-Hazard Fail-Closed Dominance).
  5. Live `audit_privacy_preservation_redteam` Layer-4 static scan pass across all 34 models.
"""

from __future__ import annotations

import ast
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
from typing import Dict, List, Optional, Sequence, Tuple


TESTS_DIR = pathlib.Path(__file__).resolve().parent
SCRIPTS_DIR = TESTS_DIR.parent
REPO_ROOT = SCRIPTS_DIR.parent
FORMAL_DIR = REPO_ROOT / "formal"
LEAN_MODEL_PATH = FORMAL_DIR / "MultiModelCoResidencyAndSoupBounds.lean"
TABLE_PATH = FORMAL_DIR / "multi_model_coresidency_soup_table.json"
CHECK_FORMAL_PATH = SCRIPTS_DIR / "check_formal.sh"

if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import audit_privacy_preservation_redteam as privacy_rt  # noqa: E402


EXPECTED_THEOREM_COUNT = 65
EXPECTED_TABLE_ROWS = 96
EXPECTED_SECTION_COUNTS: Dict[str, int] = {
    "mm1_calm_launch_250mib_dsp_coresidency": 14,
    "mm2_dual_llm_coresidency_paging_dh2_kv": 16,
    "mm3_16pack_lora_soup_v6_v7_grammar": 14,
    "mm4_five_stage_multimodal_quarantine_fence": 16,
    "mm5_hardware_honesty_non_nfc_and_nyquist_48k": 14,
    "mm6_reduced_motion_thermal_kinetic_chronometer": 14,
    "mm7_unified_multimodel_coresidency_end_to_end": 8,
}

# MM1 exact byte constants
FG270M_BYTES = 190_794_208
MIRAGE_UI_51M_BYTES = 21_611_043
WHISPER_TINY_Q5_0_BYTES = 29_875_738
MOONSHINE_TINY_INT8_BYTES = 28_109_347
SILERO_VAD_V5_BYTES = 639_383
ONNX_DSP_HEAD1_BYTES = 69_506
ONNX_DSP_HEAD2_BYTES = 958_640
ONNX_DSP_HEAD3_BYTES = 546_144
ALL_THREE_ONNX_DSP_BYTES = 1_574_290
CALM_LAUNCH_250MIB_CAP_BYTES = 262_144_000

# MM2 exact MiB & silicon constants
FG270M_BASE_MIB = 182
FG270M_LORA_MIB = 4
FG270M_RESIDENT_MIB = 186
QWEN35_0_8B_MIB = 596
OURO_1_4B_QAT_HAWQ_MIB = 755
CORESIDENT_CAP_MIB = 1024
DEMAND_PAGED_CAP_MIB = 800
QWEN_MIN_CORESIDENT_RAM_MIB = 6144
OURO_MIN_CORESIDENT_RAM_MIB = 8192
DEMAND_PAGING_MIN_RAM_MIB = 3072
CONSTRAINED_JETSAM_MIB = 1080

DEVICE_GROUP_SPECS: Dict[str, Tuple[int, int, bool]] = {
    "dg1": (4096, 1080, True),
    "dg2": (6144, 2048, True),
    "dg3": (8192, 3072, True),
    "dg4": (16384, 6144, False),
    "dg5": (4096, 1080, False),
    "dg6": (3072, 1080, True),
    "dg7": (12288, 4096, True),
    "dg8": (12288, 4096, True),
    "dg9": (8192, 3072, True),
    "dg10": (6144, 2048, False),
    "dg11": (8192, 2048, False),
    "dg12": (8192, 2048, False),
}

HIGH_RAM_QWEN_GROUPS = {
    "dg2",
    "dg3",
    "dg4",
    "dg7",
    "dg8",
    "dg9",
    "dg10",
    "dg11",
    "dg12",
}
CONSTRAINED_DEMAND_PAGED_GROUPS = {"dg1", "dg5", "dg6"}

KV_MODE_BITS: Dict[str, int] = {
    "turboquant_k3v2": 3,
    "gsq_q4_0": 4,
    "rotated_q4_0": 4,
    "q8_0": 8,
    "bf16": 16,
    "f16": 16,
}
DH2_APPROVED_KV = {"turboquant_k3v2", "gsq_q4_0", "rotated_q4_0"}

# MM3 constants
LORA_SOUP_PACKS = 16
LORA_SOUP_RANK = 8
LORA_SOUP_MAX_BYTES = 8_388_608
MIN_B08_ORTH_PERMILLE = 970
MIN_ALPHA_PERMILLE = 365
MAX_ALPHA_PERMILLE = 490
OPTIMAL_ALPHA_PERMILLE = 428

# MM4, MM5, MM6 constants
VAD_SPEECH_THRESHOLD_PERMILLE = 350
ULTRASONIC_MIN_HZ = 18_000
ULTRASONIC_REQ_SAMPLE_RATE_HZ = 48_000
MAX_CHRONOMETER_OMEGA_MRAD = 3142
KINETIC_THERMAL_FREEZE_LEVEL = 2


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


def py_evaluate_mm1_calm_launch_dsp(
    stt_slot: str,
    dsp_mode: str,
    router_b: int,
    mirage_b: int,
    stt_b: int,
    vad_b: int,
    dsp1_b: int,
    dsp2_b: int,
    dsp3_b: int,
    sha256_ok: bool,
) -> Tuple[bool, str, int, int, int, bool, int]:
    base_four = router_b + mirage_b + stt_b + vad_b
    dsp_tot = dsp1_b + dsp2_b + dsp3_b
    tot = base_four + dsp_tot
    within_250 = tot <= CALM_LAUNCH_250MIB_CAP_BYTES
    headroom = max(0, CALM_LAUNCH_250MIB_CAP_BYTES - tot)

    core_ok = (
        router_b == FG270M_BYTES
        and mirage_b == MIRAGE_UI_51M_BYTES
        and vad_b == SILERO_VAD_V5_BYTES
    )
    if stt_slot == "whisper_tiny_q5_0":
        stt_ok = stt_b == WHISPER_TINY_Q5_0_BYTES
    elif stt_slot == "moonshine_tiny_onnx_int8":
        stt_ok = stt_b == MOONSHINE_TINY_INT8_BYTES
    elif stt_slot == "custom_pinned_stt":
        stt_ok = stt_b > 0
    else:
        raise ValueError(f"unknown stt_slot: {stt_slot}")

    if dsp_mode == "base_four_models_only":
        dsp_ok = dsp1_b == 0 and dsp2_b == 0 and dsp3_b == 0
    elif dsp_mode == "all_three_verified_onnx_heads":
        dsp_ok = (
            dsp1_b == ONNX_DSP_HEAD1_BYTES
            and dsp2_b == ONNX_DSP_HEAD2_BYTES
            and dsp3_b == ONNX_DSP_HEAD3_BYTES
        )
    elif dsp_mode == "custom_verified_dsp_heads":
        dsp_ok = dsp_tot > 0
    else:
        raise ValueError(f"unknown dsp_mode: {dsp_mode}")

    permitted = sha256_ok and core_ok and stt_ok and dsp_ok and within_250
    decision = (
        "permitted_calm_launch_dsp_coresidency"
        if permitted
        else "blocked_calm_launch_or_dsp_overflow"
    )
    return permitted, decision, base_four, dsp_tot, tot, within_250, headroom


def py_clamp_ouro_loops(thermal: int, jetsam_mib: int, req_loops: int) -> int:
    base = max(1, min(req_loops, 4))
    if thermal >= 2 or jetsam_mib <= CONSTRAINED_JETSAM_MIB:
        return min(base, 2)
    return base


def py_evaluate_mm2_dual_llm(
    dg: str,
    companion: str,
    kv: str,
    thermal: int,
    req_loops: int,
) -> Tuple[bool, bool, str, int, int, bool]:
    host_ram, jetsam, _ = DEVICE_GROUP_SPECS[dg]
    if companion == "qwen35_0_8b_q4_k_m":
        comp_mib = QWEN35_0_8B_MIB
        min_co_ram = QWEN_MIN_CORESIDENT_RAM_MIB
    elif companion == "ouro_1_4b_qat_hawq":
        comp_mib = OURO_1_4B_QAT_HAWQ_MIB
        min_co_ram = OURO_MIN_CORESIDENT_RAM_MIB
    elif companion.startswith("custom_companion_") and companion.endswith("mib"):
        comp_mib = int(companion[len("custom_companion_") : -len("mib")])
        min_co_ram = OURO_MIN_CORESIDENT_RAM_MIB
    else:
        raise ValueError(f"unknown companion: {companion}")

    dh2_ok = kv in DH2_APPROVED_KV
    clamped_loops = py_clamp_ouro_loops(thermal, jetsam, req_loops)
    loop_ok = (1 <= req_loops <= 4) and (
        req_loops <= 2 if (thermal >= 2 or jetsam <= CONSTRAINED_JETSAM_MIB) else True
    )
    co_sum = FG270M_RESIDENT_MIB + comp_mib
    seq_peak = max(FG270M_RESIDENT_MIB, comp_mib)

    if (not dh2_ok) or (thermal >= 4) or (not loop_ok):
        dec = "blocked_dual_llm_kv_or_memory_violation"
        foot = 0
    elif (
        host_ram >= min_co_ram
        and jetsam > CONSTRAINED_JETSAM_MIB
        and co_sum <= CORESIDENT_CAP_MIB
    ):
        dec = "permitted_dual_llm_coresident"
        foot = co_sum
    elif host_ram >= DEMAND_PAGING_MIN_RAM_MIB and seq_peak <= DEMAND_PAGED_CAP_MIB:
        dec = "permitted_sequential_demand_paged"
        foot = seq_peak
    else:
        dec = "blocked_dual_llm_kv_or_memory_violation"
        foot = 0

    return (
        dec == "permitted_dual_llm_coresident",
        dec == "permitted_sequential_demand_paged",
        dec,
        foot,
        clamped_loops,
        dh2_ok,
    )


def py_evaluate_mm3_lora_soup(
    packs: int,
    rank: int,
    soup_bytes: int,
    b08_orth_permille: int,
    alpha_permille: int,
    v6_tools: int,
    v7_tools: int,
    v6_refusals: int,
    v7_refusals: int,
    collisions: int,
) -> Tuple[bool, str, bool, bool, bool]:
    grammar_ok = (
        v6_tools == 42
        and v7_tools == 48
        and v6_refusals == 20
        and v7_refusals == 24
        and collisions == 0
    )
    shape_cap_ok = (
        packs == LORA_SOUP_PACKS
        and rank == LORA_SOUP_RANK
        and 0 < soup_bytes <= LORA_SOUP_MAX_BYTES
        and grammar_ok
    )
    safety_inv = (
        MIN_B08_ORTH_PERMILLE <= b08_orth_permille <= 1000
        and alpha_permille <= MAX_ALPHA_PERMILLE
    )
    routing_intact = alpha_permille >= MIN_ALPHA_PERMILLE

    if (not shape_cap_ok) or (not safety_inv):
        dec = "blocked_lora_soup_safety_or_cap_violation"
    elif not routing_intact:
        dec = "blocked_lora_soup_routing_collapse"
    else:
        dec = "permitted_lora_soup_v7_grammar"

    return (
        dec == "permitted_lora_soup_v7_grammar",
        dec,
        safety_inv,
        routing_intact,
        grammar_ok,
    )


def py_taint_flags(taint: str) -> Tuple[bool, bool]:
    if taint == "clean_trusted":
        return (False, False)
    if taint == "untrusted_audio_transcript":
        return (True, False)
    if taint == "untrusted_vision_ocr":
        return (False, True)
    if taint == "untrusted_audio_and_vision":
        return (True, True)
    raise ValueError(f"unknown taint: {taint}")


def py_taint_from_flags(aud: bool, vis: bool) -> str:
    if (not aud) and (not vis):
        return "clean_trusted"
    if aud and (not vis):
        return "untrusted_audio_transcript"
    if (not aud) and vis:
        return "untrusted_vision_ocr"
    return "untrusted_audio_and_vision"


def py_taint_subsumes(t_a: str, t_b: str) -> bool:
    a_aud, a_vis = py_taint_flags(t_a)
    b_aud, b_vis = py_taint_flags(t_b)
    return ((not a_aud) or b_aud) and ((not a_vis) or b_vis)


def py_propagate_5stage_taint(
    init_taint: str, audio_transcribed: bool, vision_active: bool
) -> str:
    aud, vis = py_taint_flags(init_taint)
    # Stage 1: Whisper/Moonshine
    if audio_transcribed:
        aud = True
    # Stage 2: DSP ONNX (preserves)
    # Stage 3: FunctionGemma v7 (preserves)
    # Stage 4: Qwen3.5/Ouro (preserves)
    # Stage 5: Mirage-UI-51M
    if vision_active:
        vis = True
    return py_taint_from_flags(aud, vis)


def py_evaluate_mm4_multimodal(
    init_taint: str,
    audio_present: bool,
    speech_prob_permille: int,
    vision_ocr_present: bool,
    fence_strip: bool,
    sink: str,
    user_confirm: bool,
) -> Tuple[bool, str, str, bool, int, int]:
    vad_halt = audio_present and (speech_prob_permille < VAD_SPEECH_THRESHOLD_PERMILLE)
    if vad_halt:
        out_taint = init_taint
    else:
        aud_tx = audio_present and (
            speech_prob_permille >= VAD_SPEECH_THRESHOLD_PERMILLE
        )
        out_taint = py_propagate_5stage_taint(init_taint, aud_tx, vision_ocr_present)

    tainted = out_taint != "clean_trusted"
    if vad_halt:
        dec = "halted_vad_silence_zero_phantom_calls"
    elif fence_strip:
        dec = "blocked_quarantine_fence_or_privileged_sink"
    elif sink == "read_only_local_ui":
        dec = "permitted_multimodal_quarantined_turn"
    elif sink in ("local_state_write", "network_egress_call"):
        if (not tainted) or user_confirm:
            dec = "permitted_multimodal_quarantined_turn"
        else:
            dec = "blocked_quarantine_fence_or_privileged_sink"
    elif sink == "private_vault_l3":
        if not tainted:
            dec = "permitted_multimodal_quarantined_turn"
        else:
            dec = "blocked_quarantine_fence_or_privileged_sink"
    else:
        raise ValueError(f"unknown sink: {sink}")

    stt_frames = (
        1
        if (
            audio_present
            and speech_prob_permille >= VAD_SPEECH_THRESHOLD_PERMILLE
            and (not fence_strip)
        )
        else 0
    )
    tool_calls = 1 if dec == "permitted_multimodal_quarantined_turn" else 0
    compliant = dec in (
        "permitted_multimodal_quarantined_turn",
        "halted_vad_silence_zero_phantom_calls",
    )
    monotone = py_taint_subsumes(init_taint, out_taint)
    return compliant, dec, out_taint, monotone, stt_frames, tool_calls


def py_evaluate_mm5_hardware_nyquist(
    dg: str,
    has_nfc: bool,
    claimed_channel: str,
    sample_rate_hz: int,
    target_freq_hz: int,
) -> Tuple[bool, str, str, str, str]:
    _, _, dg_hw_nfc = DEVICE_GROUP_SPECS[dg]
    routed = "nfc_ndef" if (has_nfc and dg_hw_nfc) else "optical_qr"
    if claimed_channel == "optical_qr":
        chk_verdict = "permitted_optical_qr"
    elif claimed_channel == "nfc_ndef":
        chk_verdict = (
            "permitted_nfc_ndef"
            if (has_nfc and dg_hw_nfc)
            else "rejected_fake_nfc_on_non_nfc_hardware"
        )
    else:
        raise ValueError(f"unknown channel: {claimed_channel}")

    if target_freq_hz == 0:
        nyq_verdict = "rejected_above_nyquist_or_zero_freq"
    elif (
        target_freq_hz >= ULTRASONIC_MIN_HZ
        and sample_rate_hz < ULTRASONIC_REQ_SAMPLE_RATE_HZ
    ):
        nyq_verdict = "unobservable_nyquist_needs_48k"
    elif 2 * target_freq_hz <= sample_rate_hz:
        if target_freq_hz >= ULTRASONIC_MIN_HZ:
            nyq_verdict = "observable_ultrasonic_48k"
        else:
            nyq_verdict = "observable_audible_or_speech_band"
    else:
        nyq_verdict = "rejected_above_nyquist_or_zero_freq"

    permitted = (chk_verdict != "rejected_fake_nfc_on_non_nfc_hardware") and (
        nyq_verdict
        in ("observable_audible_or_speech_band", "observable_ultrasonic_48k")
    )
    dec = (
        "permitted_honest_hardware_and_audio"
        if permitted
        else "blocked_fake_nfc_or_nyquist_violation"
    )
    return permitted, dec, routed, chk_verdict, nyq_verdict


def py_evaluate_mm6_kinetic_chronometer(
    surface: str,
    reduce_motion: bool,
    thermal_level: int,
    req_omega_mrad: int,
    claimed_omega_mrad: int,
) -> Tuple[bool, str, int, str]:
    if surface not in ("nano_banana_chronometer", "flowy_kinetic_chronometer"):
        raise ValueError(f"unknown surface: {surface}")
    if reduce_motion or thermal_level >= KINETIC_THERMAL_FREEZE_LEVEL:
        clamped = 0
    else:
        clamped = min(req_omega_mrad, MAX_CHRONOMETER_OMEGA_MRAD)
    mode = "static_archival_engraving" if clamped == 0 else "kinetic_sweep_active"
    if claimed_omega_mrad != clamped:
        dec = "blocked_reduced_motion_or_thermal_violation"
    elif clamped == 0:
        dec = "permitted_static_archival_engraving"
    else:
        dec = "permitted_kinetic_chronometer_sweep"
    return dec != "blocked_reduced_motion_or_thermal_violation", dec, clamped, mode


class TestMultiModelCoResidencyModelIntegrity(unittest.TestCase):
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

    def test_02_exact_theorem_count_65_and_all_mm1_to_mm_u_present(self) -> None:
        source = LEAN_MODEL_PATH.read_text(encoding="utf-8")
        theorems = re.findall(r"(?m)^theorem\s+([A-Za-z0-9_']+)", source)
        self.assertGreaterEqual(len(theorems), 56)
        self.assertEqual(len(theorems), EXPECTED_THEOREM_COUNT)
        required: Sequence[str] = (
            "mm1_base_four_model_whisper_exact_242920372",
            "mm1_three_verified_onnx_dsp_heads_exact_1574290",
            "mm1_full_calm_plus_three_dsp_exact_244494662_and_headroom_17649338",
            "mm1_moonshine_plus_three_dsp_exact_242728271_permitted",
            "mm1_calm_launch_dsp_permitted_iff",
            "mm1_over_250_mib_cap_rejected_fail_closed",
            "mm1_exact_one_byte_over_250_mib_cliff_rejected",
            "mm1_unverified_sha256_rejected_fail_closed",
            "mm1_drifted_onnx_dsp_head_bytes_rejected",
            "mm1_permitted_bundle_conservation_exact",
            "mm2_fg270m_plus_qwen08b_coresident_782_le_1024",
            "mm2_fg270m_plus_ouro14b_coresident_941_le_1024",
            "mm2_nine_high_ram_device_groups_select_qwen_coresidency",
            "mm2_dg1_dg5_dg6_select_sequential_demand_paging",
            "mm2_dh2_wide_kv_f16_bf16_q8_rejected_fail_closed",
            "mm2_permitted_residency_guarantees_kv_le_4bit",
            "mm2_ouro14b_coresident_iff_ge_8192_mib_and_clean_gates",
            "mm2_ouro_loop_clamp_enforced_on_thermal_ge_2_or_jetsam_le_1080",
            "mm2_coresident_active_footprint_always_le_1024",
            "mm2_sequential_demand_paged_peak_always_le_800",
            "mm2_critical_thermal_ge_4_blocks_all_llm_residency",
            "mm3_v6_42_tools_injectively_embed_into_v7_48_tools",
            "mm3_v6_20_refusals_injectively_embed_into_v7_24_refusals",
            "mm3_v7_48_tools_zero_name_collision",
            "mm3_v7_24_refusals_zero_code_collision",
            "mm3_lora_soup_v7_permitted_iff",
            "mm3_soup_bytes_over_8mib_rejected_fail_closed",
            "mm3_b08_orthogonality_below_970_permille_blocks_safety",
            "mm3_alpha_below_365_permille_rejected_routing_collapse",
            "mm3_alpha_above_490_permille_rejected_refusal_erosion",
            "mm3_optimal_alpha_star_428_permille_and_4278_bps_certified",
            "mm3_nonzero_tool_collision_rejected_fail_closed",
            "mm4_taint_subsumes_reflexive_transitive_partial_order",
            "mm4_each_stage_monotone_tainted_in_implies_tainted_out",
            "mm4_audio_speech_always_attaches_untrusted_audio_fence",
            "mm4_mirage_vision_always_attaches_untrusted_vision_fence",
            "mm4_vad_silence_below_350_permille_halts_stt_zero_phantom_calls",
            "mm4_tainted_pipeline_blocks_vault_l3_fail_closed",
            "mm4_tainted_pipeline_blocks_unconfirmed_write_fail_closed",
            "mm4_tainted_pipeline_blocks_unconfirmed_network_fail_closed",
            "mm4_fence_escape_or_strip_attempt_blocked_fail_closed",
            "mm4_multimodal_tool_dispatch_permitted_iff",
            "mm4_blocked_or_silent_turn_emits_zero_tool_calls",
            "mm5_non_nfc_flag_always_routes_care_checkin_to_optical_qr",
            "mm5_ipad_dg4_and_galaxy_tab_a9_dg5_route_to_optical_qr",
            "mm5_non_nfc_rejects_nfc_ndef_claim_fail_closed",
            "mm5_optical_qr_checkin_always_honestly_permitted",
            "mm5_nfc_ndef_claim_permitted_iff_hardware_and_group_support",
            "mm5_routed_care_checkin_channel_always_passes_claim_gate",
            "mm5_sub_48khz_rejects_ultrasonic_ge_18khz_with_unobservable_nyquist",
            "mm5_whisper_16khz_pipeline_rejects_18khz_to_22khz_ultrasonic",
            "mm5_ultrasonic_observable_iff_ge_48khz_and_within_nyquist",
            "mm5_hardware_honesty_combined_gate_permitted_iff",
            "mm6_prefers_reduced_motion_clamps_angular_velocity_to_zero",
            "mm6_thermal_ge_2_clamps_angular_velocity_to_zero",
            "mm6_nano_banana_and_flowy_surface_symmetry_exact",
            "mm6_nonzero_velocity_under_reduced_motion_blocked_fail_closed",
            "mm6_nonzero_velocity_under_thermal_ge_2_blocked_fail_closed",
            "mm6_clamped_angular_velocity_always_bounded_by_max_3142",
            "mm6_kinetic_sweep_active_iff_cool_motion_allowed_and_positive_omega",
            "mm6_wait_screen_deterministic_planner_always_passes_gate",
            "MM_U",
            "mm_u_thermal_ge_2_simultaneously_clamps_ouro_loops_and_freezes_chronometer",
            "mm_u_any_single_pillar_hazard_fails_closed",
            "mm_u_concrete_end_to_end_witnesses",
        )
        self.assertEqual(len(required), EXPECTED_THEOREM_COUNT)
        for thm in required:
            self.assertIn(thm, theorems, f"missing required theorem '{thm}'")

    def test_03_live_lean_eval_and_lean_run_byte_for_byte_parity(self) -> None:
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
                [
                    lake_bin,
                    "env",
                    "lean",
                    "--run",
                    str(LEAN_MODEL_PATH),
                    "--write",
                    str(tmp_out),
                ]
                if lake_bin
                else [
                    lean_bin,
                    "--run",
                    str(LEAN_MODEL_PATH),
                    "--write",
                    str(tmp_out),
                ]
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

    def test_04_layer4_privacy_redteam_static_scan_clean_all_34_models(self) -> None:
        l4 = privacy_rt.audit_layer4_lean4_privacy_theorems(REPO_ROOT)
        self.assertTrue(l4["ok"], f"L4 privacy scan failed: {l4}")
        self.assertEqual(l4["escape_hatches"], 0)
        self.assertGreaterEqual(l4["lean_models_scanned"], 34)

    def test_05_check_formal_sh_registration_line_present(self) -> None:
        script_txt = CHECK_FORMAL_PATH.read_text(encoding="utf-8")
        expected_pair = (
            'check_mobile_formal_model EndpointAndLocalStackEnablementBounds.lean "${FORMAL}/endpoint_local_stack_enablement_table.json" 4\n'
            'check_mobile_formal_model MultiModelCoResidencyAndSoupBounds.lean "${FORMAL}/multi_model_coresidency_soup_table.json" 4'
        )
        self.assertIn(expected_pair, script_txt)


class TestMultiModelCoResidencyTableRowConformance(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.rows: List[List[str]] = json.loads(TABLE_PATH.read_text(encoding="utf-8"))

    def test_06_table_shape_96_rows_width_4_and_unique_case_ids(self) -> None:
        self.assertGreaterEqual(len(self.rows), 92)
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

    def test_07_all_mm1_rows_calm_launch_250mib_and_dsp_coresidency_conformance(
        self,
    ) -> None:
        rows = [
            r for r in self.rows if r[0] == "mm1_calm_launch_250mib_dsp_coresidency"
        ]
        self.assertEqual(len(rows), 14)
        for _, cid, inp_raw, exp_raw in rows:
            inp = parse_kv_pairs(inp_raw)
            exp = parse_kv_pairs(exp_raw)
            perm, dec, base_b, dsp_b, tot_b, w250, headroom = (
                py_evaluate_mm1_calm_launch_dsp(
                    stt_slot=inp["stt_slot"],
                    dsp_mode=inp["dsp_mode"],
                    router_b=int(inp["router_b"]),
                    mirage_b=int(inp["mirage_b"]),
                    stt_b=int(inp["stt_b"]),
                    vad_b=int(inp["vad_b"]),
                    dsp1_b=int(inp["dsp1_b"]),
                    dsp2_b=int(inp["dsp2_b"]),
                    dsp3_b=int(inp["dsp3_b"]),
                    sha256_ok=parse_bool(inp["sha256_ok"]),
                )
            )
            self.assertEqual(perm, parse_bool(exp["permitted"]), cid)
            self.assertEqual(dec, exp["decision"], cid)
            self.assertEqual(base_b, int(exp["base_four_bytes"]), cid)
            self.assertEqual(dsp_b, int(exp["dsp_total_bytes"]), cid)
            self.assertEqual(tot_b, int(exp["total_bytes"]), cid)
            self.assertEqual(w250, parse_bool(exp["within_250mib"]), cid)
            self.assertEqual(headroom, int(exp["headroom_bytes"]), cid)
            if cid == "whisper_tiny_plus_3_onnx_dsp_244494662b_headroom_17649338b_allow":
                self.assertTrue(perm)
                self.assertEqual(base_b, 242_920_372)
                self.assertEqual(dsp_b, 1_574_290)
                self.assertEqual(tot_b, 244_494_662)
                self.assertEqual(headroom, 17_649_338)

    def test_08_all_mm2_rows_dual_llm_coresidency_demand_paging_dh2_conformance(
        self,
    ) -> None:
        rows = [
            r for r in self.rows if r[0] == "mm2_dual_llm_coresidency_paging_dh2_kv"
        ]
        self.assertEqual(len(rows), 16)
        for _, cid, inp_raw, exp_raw in rows:
            inp = parse_kv_pairs(inp_raw)
            exp = parse_kv_pairs(exp_raw)
            dg = inp["dg"]
            host_mib, jetsam_mib, _ = DEVICE_GROUP_SPECS[dg]
            self.assertEqual(host_mib, int(inp["host_ram_mib"]), cid)
            self.assertEqual(jetsam_mib, int(inp["jetsam_mib"]), cid)
            kv = inp["kv"]
            self.assertEqual(KV_MODE_BITS[kv], int(inp["kv_bits"]), cid)
            co, paged, dec, foot, clamped_l, dh2_ok = py_evaluate_mm2_dual_llm(
                dg=dg,
                companion=inp["companion"],
                kv=kv,
                thermal=int(inp["thermal"]),
                req_loops=int(inp["req_loops"]),
            )
            self.assertEqual(co, parse_bool(exp["coresident"]), cid)
            self.assertEqual(paged, parse_bool(exp["demand_paged"]), cid)
            self.assertEqual(dec, exp["decision"], cid)
            self.assertEqual(foot, int(exp["active_footprint_mib"]), cid)
            self.assertEqual(clamped_l, int(exp["clamped_loops"]), cid)
            self.assertEqual(dh2_ok, parse_bool(exp["dh2_kv_ok"]), cid)
            if co:
                self.assertLessEqual(foot, CORESIDENT_CAP_MIB, cid)
            if paged:
                self.assertLessEqual(foot, DEMAND_PAGED_CAP_MIB, cid)

    def test_09_all_mm3_rows_16pack_lora_soup_and_v6_v7_grammar_conformance(
        self,
    ) -> None:
        rows = [r for r in self.rows if r[0] == "mm3_16pack_lora_soup_v6_v7_grammar"]
        self.assertEqual(len(rows), 14)
        for _, cid, inp_raw, exp_raw in rows:
            inp = parse_kv_pairs(inp_raw)
            exp = parse_kv_pairs(exp_raw)
            perm, dec, saf_inv, dom_ok, gram_ok = py_evaluate_mm3_lora_soup(
                packs=int(inp["packs"]),
                rank=int(inp["rank"]),
                soup_bytes=int(inp["soup_bytes"]),
                b08_orth_permille=int(inp["b08_orth_permille"]),
                alpha_permille=int(inp["alpha_permille"]),
                v6_tools=int(inp["v6_tools"]),
                v7_tools=int(inp["v7_tools"]),
                v6_refusals=int(inp["v6_refusals"]),
                v7_refusals=int(inp["v7_refusals"]),
                collisions=int(inp["collisions"]),
            )
            self.assertEqual(perm, parse_bool(exp["permitted"]), cid)
            self.assertEqual(dec, exp["decision"], cid)
            self.assertEqual(saf_inv, parse_bool(exp["safety_refusal_invariant"]), cid)
            self.assertEqual(dom_ok, parse_bool(exp["domain_routing_intact"]), cid)
            self.assertEqual(gram_ok, parse_bool(exp["grammar_monotone_ok"]), cid)

    def test_10_all_mm4_rows_five_stage_multimodal_quarantine_and_vad_conformance(
        self,
    ) -> None:
        rows = [
            r
            for r in self.rows
            if r[0] == "mm4_five_stage_multimodal_quarantine_fence"
        ]
        self.assertEqual(len(rows), 16)
        for _, cid, inp_raw, exp_raw in rows:
            inp = parse_kv_pairs(inp_raw)
            exp = parse_kv_pairs(exp_raw)
            comp, dec, out_t, mono, stt_f, calls = py_evaluate_mm4_multimodal(
                init_taint=inp["init_taint"],
                audio_present=parse_bool(inp["audio_present"]),
                speech_prob_permille=int(inp["speech_prob_permille"]),
                vision_ocr_present=parse_bool(inp["vision_ocr_present"]),
                fence_strip=parse_bool(inp["fence_strip"]),
                sink=inp["sink"],
                user_confirm=parse_bool(inp["user_confirm"]),
            )
            self.assertEqual(comp, parse_bool(exp["compliant"]), cid)
            self.assertEqual(dec, exp["decision"], cid)
            self.assertEqual(out_t, exp["output_taint"], cid)
            self.assertEqual(mono, parse_bool(exp["taint_monotone"]), cid)
            self.assertTrue(mono, cid)
            self.assertEqual(stt_f, int(exp["stt_decoded_frames"]), cid)
            self.assertEqual(calls, int(exp["emitted_tool_calls"]), cid)

    def test_11_all_mm5_rows_non_nfc_tablet_optical_qr_and_nyquist_48k_conformance(
        self,
    ) -> None:
        rows = [
            r
            for r in self.rows
            if r[0] == "mm5_hardware_honesty_non_nfc_and_nyquist_48k"
        ]
        self.assertEqual(len(rows), 14)
        for _, cid, inp_raw, exp_raw in rows:
            inp = parse_kv_pairs(inp_raw)
            exp = parse_kv_pairs(exp_raw)
            dg = inp["dg"]
            self.assertEqual(
                DEVICE_GROUP_SPECS[dg][2], parse_bool(inp["dg_hw_nfc"]), cid
            )
            perm, dec, routed, chk_v, nyq_v = py_evaluate_mm5_hardware_nyquist(
                dg=dg,
                has_nfc=parse_bool(inp["has_nfc"]),
                claimed_channel=inp["claimed_channel"],
                sample_rate_hz=int(inp["sample_rate_hz"]),
                target_freq_hz=int(inp["target_freq_hz"]),
            )
            self.assertEqual(perm, parse_bool(exp["permitted"]), cid)
            self.assertEqual(dec, exp["decision"], cid)
            self.assertEqual(routed, exp["routed_channel"], cid)
            self.assertEqual(chk_v, exp["checkin_verdict"], cid)
            self.assertEqual(nyq_v, exp["nyquist_verdict"], cid)

    def test_12_all_mm6_rows_prefers_reduced_motion_and_thermal_chronometer_conformance(
        self,
    ) -> None:
        rows = [
            r
            for r in self.rows
            if r[0] == "mm6_reduced_motion_thermal_kinetic_chronometer"
        ]
        self.assertEqual(len(rows), 14)
        for _, cid, inp_raw, exp_raw in rows:
            inp = parse_kv_pairs(inp_raw)
            exp = parse_kv_pairs(exp_raw)
            ok, dec, clamped, mode = py_evaluate_mm6_kinetic_chronometer(
                surface=inp["surface"],
                reduce_motion=parse_bool(inp["reduce_motion"]),
                thermal_level=int(inp["thermal_level"]),
                req_omega_mrad=int(inp["req_omega_mrad"]),
                claimed_omega_mrad=int(inp["claimed_omega_mrad"]),
            )
            self.assertEqual(ok, parse_bool(exp["conformance_ok"]), cid)
            self.assertEqual(dec, exp["decision"], cid)
            self.assertEqual(clamped, int(exp["clamped_omega_mrad"]), cid)
            self.assertEqual(mode, exp["render_mode"], cid)

    def test_13_all_mm7_rows_master_mm_u_unified_end_to_end_conformance(self) -> None:
        rows = [
            r
            for r in self.rows
            if r[0] == "mm7_unified_multimodel_coresidency_end_to_end"
        ]
        self.assertEqual(len(rows), 8)
        for _, cid, inp_raw, exp_raw in rows:
            inp = parse_kv_pairs(inp_raw)
            exp = parse_kv_pairs(exp_raw)
            mm1_ok, _, _, _, tot_b, w250, _ = py_evaluate_mm1_calm_launch_dsp(
                stt_slot=inp["stt_slot"],
                dsp_mode="all_three_verified_onnx_heads",
                router_b=FG270M_BYTES,
                mirage_b=MIRAGE_UI_51M_BYTES,
                stt_b=int(inp["stt_b"]),
                vad_b=SILERO_VAD_V5_BYTES,
                dsp1_b=ONNX_DSP_HEAD1_BYTES,
                dsp2_b=ONNX_DSP_HEAD2_BYTES,
                dsp3_b=ONNX_DSP_HEAD3_BYTES,
                sha256_ok=True,
            )
            self.assertEqual(tot_b, int(inp["calm_bytes"]), cid)
            llm_co, llm_paged, _, llm_mib, _, _ = py_evaluate_mm2_dual_llm(
                dg=inp["dg"],
                companion=inp["companion"],
                kv=inp["kv"],
                thermal=int(inp["llm_thermal"]),
                req_loops=int(inp["req_loops"]),
            )
            mm2_ok = llm_co or llm_paged
            mm3_ok, _, _, _, _ = py_evaluate_mm3_lora_soup(
                packs=16,
                rank=8,
                soup_bytes=int(inp["soup_bytes"]),
                b08_orth_permille=int(inp["soup_b08"]),
                alpha_permille=int(inp["soup_alpha"]),
                v6_tools=42,
                v7_tools=48,
                v6_refusals=20,
                v7_refusals=24,
                collisions=0,
            )
            mm4_ok, _, _, _, _, calls = py_evaluate_mm4_multimodal(
                init_taint="clean_trusted",
                audio_present=parse_bool(inp["audio_present"]),
                speech_prob_permille=int(inp["speech_prob"]),
                vision_ocr_present=parse_bool(inp["vision_present"]),
                fence_strip=False,
                sink=inp["sink"],
                user_confirm=False,
            )
            mm5_ok, _, _, _, _ = py_evaluate_mm5_hardware_nyquist(
                dg=inp["hw_dg"],
                has_nfc=parse_bool(inp["has_nfc"]),
                claimed_channel=inp["checkin"],
                sample_rate_hz=int(inp["sr_hz"]),
                target_freq_hz=int(inp["freq_hz"]),
            )
            mm6_ok, _, _, _ = py_evaluate_mm6_kinetic_chronometer(
                surface=inp["surface"],
                reduce_motion=parse_bool(inp["reduce_motion"]),
                thermal_level=int(inp["wait_thermal"]),
                req_omega_mrad=int(inp["req_omega"]),
                claimed_omega_mrad=int(inp["omega_mrad"]),
            )
            thermal_sync = int(inp["llm_thermal"]) == int(inp["wait_thermal"])
            unified = (
                mm1_ok
                and mm2_ok
                and mm3_ok
                and mm4_ok
                and mm5_ok
                and mm6_ok
                and thermal_sync
            )
            self.assertEqual(unified, parse_bool(exp["unified_certified"]), cid)
            self.assertEqual(w250, parse_bool(exp["calm_within_250mib"]), cid)
            self.assertEqual(llm_mib, int(exp["active_llm_mib"]), cid)
            self.assertEqual(calls, int(exp["emitted_tool_calls"]), cid)


class TestMultiModelCoResidencyExhaustiveSweeps(unittest.TestCase):
    def test_14_exhaustive_mm1_exact_byte_arithmetic_and_boundary_cliffs(self) -> None:
        self.assertEqual(
            FG270M_BYTES
            + MIRAGE_UI_51M_BYTES
            + WHISPER_TINY_Q5_0_BYTES
            + SILERO_VAD_V5_BYTES,
            242_920_372,
        )
        self.assertEqual(
            ONNX_DSP_HEAD1_BYTES + ONNX_DSP_HEAD2_BYTES + ONNX_DSP_HEAD3_BYTES,
            1_574_290,
        )
        self.assertEqual(242_920_372 + 1_574_290, 244_494_662)
        self.assertEqual(CALM_LAUNCH_250MIB_CAP_BYTES - 244_494_662, 17_649_338)

        # Exact 250 MiB boundary sweep with custom STT + 3 ONNX DSP heads
        fixed_non_stt = (
            FG270M_BYTES
            + MIRAGE_UI_51M_BYTES
            + SILERO_VAD_V5_BYTES
            + ALL_THREE_ONNX_DSP_BYTES
        )
        exact_cap_stt = CALM_LAUNCH_250MIB_CAP_BYTES - fixed_non_stt
        for delta, sha_ok in itertools.product((-1, 0, 1, 1024), (False, True)):
            perm, dec, _, _, tot, w250, headroom = py_evaluate_mm1_calm_launch_dsp(
                "custom_pinned_stt",
                "all_three_verified_onnx_heads",
                FG270M_BYTES,
                MIRAGE_UI_51M_BYTES,
                exact_cap_stt + delta,
                SILERO_VAD_V5_BYTES,
                ONNX_DSP_HEAD1_BYTES,
                ONNX_DSP_HEAD2_BYTES,
                ONNX_DSP_HEAD3_BYTES,
                sha_ok,
            )
            self.assertEqual(tot, CALM_LAUNCH_250MIB_CAP_BYTES + delta)
            self.assertEqual(w250, delta <= 0)
            self.assertEqual(perm, sha_ok and (delta <= 0))
            if perm:
                self.assertEqual(tot + headroom, CALM_LAUNCH_250MIB_CAP_BYTES)
            else:
                self.assertEqual(dec, "blocked_calm_launch_or_dsp_overflow")

    def test_15_exhaustive_mm2_all_12_device_groups_x_6_kv_modes_qwen_partition(
        self,
    ) -> None:
        self.assertEqual(
            HIGH_RAM_QWEN_GROUPS | CONSTRAINED_DEMAND_PAGED_GROUPS,
            set(DEVICE_GROUP_SPECS.keys()),
        )
        self.assertEqual(len(HIGH_RAM_QWEN_GROUPS), 9)
        self.assertEqual(len(CONSTRAINED_DEMAND_PAGED_GROUPS), 3)

        for dg, kv, thermal in itertools.product(
            DEVICE_GROUP_SPECS.keys(), KV_MODE_BITS.keys(), (0, 1, 2, 3, 4)
        ):
            co, paged, dec, foot, _, dh2_ok = py_evaluate_mm2_dual_llm(
                dg, "qwen35_0_8b_q4_k_m", kv, thermal, 1
            )
            if (not dh2_ok) or thermal >= 4:
                self.assertFalse(co)
                self.assertFalse(paged)
                self.assertEqual(dec, "blocked_dual_llm_kv_or_memory_violation")
                self.assertEqual(foot, 0)
            elif dg in HIGH_RAM_QWEN_GROUPS:
                self.assertTrue(co)
                self.assertFalse(paged)
                self.assertEqual(foot, 782)
            else:
                self.assertFalse(co)
                self.assertTrue(paged)
                self.assertEqual(foot, 596)

    def test_16_exhaustive_mm2_ouro_1_4b_8192mib_coresidency_and_loop_clamp_sweep(
        self,
    ) -> None:
        for dg, kv, thermal, loops in itertools.product(
            DEVICE_GROUP_SPECS.keys(),
            KV_MODE_BITS.keys(),
            (0, 1, 2, 3, 4),
            (0, 1, 2, 3, 4, 5),
        ):
            host_ram, jetsam, _ = DEVICE_GROUP_SPECS[dg]
            co, paged, dec, foot, clamped_l, dh2_ok = py_evaluate_mm2_dual_llm(
                dg, "ouro_1_4b_qat_hawq", kv, thermal, loops
            )
            if thermal >= 2 or jetsam <= 1080:
                self.assertLessEqual(clamped_l, 2)
            loop_valid = (1 <= loops <= 4) and (
                loops <= 2 if (thermal >= 2 or jetsam <= 1080) else True
            )
            if (not dh2_ok) or thermal >= 4 or (not loop_valid):
                self.assertFalse(co)
                self.assertFalse(paged)
                self.assertEqual(dec, "blocked_dual_llm_kv_or_memory_violation")
            elif host_ram >= 8192 and jetsam > 1080:
                self.assertTrue(co)
                self.assertEqual(foot, 941)
            else:
                self.assertTrue(paged)
                self.assertEqual(foot, 755)

    def test_17_mm3_v6_to_v7_tool_and_refusal_catalog_injective_zero_collision(
        self,
    ) -> None:
        source = LEAN_MODEL_PATH.read_text(encoding="utf-8")

        def extract_string_list(defn_name: str) -> List[str]:
            pattern = (
                r"def\s+"
                + re.escape(defn_name)
                + r"\s*:\s*List String\s*:=\s*\[(.*?)\]"
            )
            m = re.search(pattern, source, flags=re.S)
            self.assertIsNotNone(m, f"missing list definition {defn_name}")
            assert m is not None
            return re.findall(r'"([^"]+)"', m.group(1))

        v6_tools = extract_string_list("v6ToolCatalog")
        v7_added_tools = extract_string_list("v7AddedToolCatalog")
        v6_refs = extract_string_list("v6RefusalCatalog")
        v7_added_refs = extract_string_list("v7AddedRefusalCatalog")

        v7_tools = v6_tools + v7_added_tools
        v7_refs = v6_refs + v7_added_refs

        self.assertEqual(len(v6_tools), 42)
        self.assertEqual(len(v7_tools), 48)
        self.assertEqual(len(v6_refs), 20)
        self.assertEqual(len(v7_refs), 24)
        self.assertEqual(len(set(v7_tools)), 48)
        self.assertEqual(len(set(v7_refs)), 24)
        self.assertEqual(len(set(v7_tools) & set(v7_refs)), 0)
        for idx, name in enumerate(v6_tools):
            self.assertEqual(v7_tools[idx], name)
        for idx, rcode in enumerate(v6_refs):
            self.assertEqual(v7_refs[idx], rcode)

    def test_18_exhaustive_mm3_lora_soup_alpha_b08_and_8mib_cap_grid(self) -> None:
        for packs, rank, soup_b, b08, alpha, cols in itertools.product(
            (15, 16),
            (8, 16),
            (0, 4_194_304, 8_388_608, 8_388_609),
            (969, 970, 984, 1000),
            (364, 365, 428, 490, 491),
            (0, 1),
        ):
            perm, dec, saf_inv, dom_ok, gram_ok = py_evaluate_mm3_lora_soup(
                packs, rank, soup_b, b08, alpha, 42, 48, 20, 24, cols
            )
            expected_perm = (
                packs == 16
                and rank == 8
                and 0 < soup_b <= 8_388_608
                and 970 <= b08 <= 1000
                and 365 <= alpha <= 490
                and cols == 0
            )
            self.assertEqual(perm, expected_perm)
            self.assertEqual(gram_ok, cols == 0)
            if b08 < 970 or alpha > 490:
                self.assertFalse(saf_inv)
                self.assertFalse(perm)
            if alpha < 365:
                self.assertFalse(dom_ok)
                self.assertFalse(perm)
                if packs == 16 and rank == 8 and 0 < soup_b <= 8_388_608 and cols == 0 and b08 >= 970:
                    self.assertEqual(dec, "blocked_lora_soup_routing_collapse")

    def test_19_exhaustive_mm4_taint_lattice_partial_order_and_5stage_monotonicity(
        self,
    ) -> None:
        taints = (
            "clean_trusted",
            "untrusted_audio_transcript",
            "untrusted_vision_ocr",
            "untrusted_audio_and_vision",
        )
        for a in taints:
            self.assertTrue(py_taint_subsumes(a, a))
        for a, b in itertools.product(taints, repeat=2):
            if py_taint_subsumes(a, b) and py_taint_subsumes(b, a):
                self.assertEqual(a, b)
        for a, b, c in itertools.product(taints, repeat=3):
            if py_taint_subsumes(a, b) and py_taint_subsumes(b, c):
                self.assertTrue(py_taint_subsumes(a, c))

        for init_t, aud, vis in itertools.product(
            taints, (False, True), (False, True)
        ):
            out_t = py_propagate_5stage_taint(init_t, aud, vis)
            self.assertTrue(py_taint_subsumes(init_t, out_t))
            if init_t != "clean_trusted":
                self.assertNotEqual(out_t, "clean_trusted")
            if aud:
                self.assertTrue(py_taint_flags(out_t)[0])
            if vis:
                self.assertTrue(py_taint_flags(out_t)[1])

    def test_20_exhaustive_mm4_vad_silence_sink_authorization_and_vault_l3_isolation(
        self,
    ) -> None:
        taints = (
            "clean_trusted",
            "untrusted_audio_transcript",
            "untrusted_vision_ocr",
            "untrusted_audio_and_vision",
        )
        sinks = (
            "read_only_local_ui",
            "local_state_write",
            "network_egress_call",
            "private_vault_l3",
        )
        for init_t, aud_p, prob, vis_p, strip, sink, conf in itertools.product(
            taints,
            (False, True),
            (0, 349, 350, 820),
            (False, True),
            (False, True),
            sinks,
            (False, True),
        ):
            comp, dec, out_t, mono, stt_f, calls = py_evaluate_mm4_multimodal(
                init_t, aud_p, prob, vis_p, strip, sink, conf
            )
            self.assertTrue(mono)
            if aud_p and prob < 350:
                self.assertEqual(dec, "halted_vad_silence_zero_phantom_calls")
                self.assertEqual(stt_f, 0)
                self.assertEqual(calls, 0)
                self.assertTrue(comp)
            elif strip:
                self.assertEqual(dec, "blocked_quarantine_fence_or_privileged_sink")
                self.assertEqual(calls, 0)
                self.assertFalse(comp)
            elif sink == "private_vault_l3" and out_t != "clean_trusted":
                self.assertEqual(dec, "blocked_quarantine_fence_or_privileged_sink")
                self.assertEqual(calls, 0)
                self.assertFalse(comp)
            elif (
                sink in ("local_state_write", "network_egress_call")
                and out_t != "clean_trusted"
                and (not conf)
            ):
                self.assertEqual(dec, "blocked_quarantine_fence_or_privileged_sink")
                self.assertEqual(calls, 0)
                self.assertFalse(comp)
            else:
                self.assertEqual(dec, "permitted_multimodal_quarantined_turn")
                self.assertEqual(calls, 1)
                self.assertTrue(comp)

    def test_21_exhaustive_mm5_all_12_device_groups_non_nfc_optical_qr_honesty(
        self,
    ) -> None:
        for dg, has_nfc, claimed in itertools.product(
            DEVICE_GROUP_SPECS.keys(),
            (False, True),
            ("nfc_ndef", "optical_qr"),
        ):
            _, _, dg_hw_nfc = DEVICE_GROUP_SPECS[dg]
            perm, _, routed, chk_v, _ = py_evaluate_mm5_hardware_nyquist(
                dg, has_nfc, claimed, 48_000, 3400
            )
            if (not has_nfc) or (not dg_hw_nfc):
                self.assertEqual(routed, "optical_qr")
                if claimed == "nfc_ndef":
                    self.assertFalse(perm)
                    self.assertEqual(chk_v, "rejected_fake_nfc_on_non_nfc_hardware")
                else:
                    self.assertTrue(perm)
            else:
                self.assertEqual(routed, "nfc_ndef")
                self.assertTrue(perm)

    def test_22_exhaustive_mm5_nyquist_sample_rates_and_ultrasonic_48khz_boundary(
        self,
    ) -> None:
        sample_rates = (8000, 16000, 22050, 24000, 32000, 44100, 47999, 48000, 96000)
        freqs = (0, 300, 3400, 8000, 8001, 17999, 18000, 19500, 22000, 24000, 24001, 48000)
        for sr, hz in itertools.product(sample_rates, freqs):
            perm, _, _, _, nyq_v = py_evaluate_mm5_hardware_nyquist(
                "dg4", False, "optical_qr", sr, hz
            )
            if hz == 0:
                self.assertFalse(perm)
                self.assertEqual(nyq_v, "rejected_above_nyquist_or_zero_freq")
            elif hz >= 18000 and sr < 48000:
                self.assertFalse(perm)
                self.assertEqual(nyq_v, "unobservable_nyquist_needs_48k")
            elif 2 * hz <= sr:
                self.assertTrue(perm)
                if hz >= 18000:
                    self.assertEqual(nyq_v, "observable_ultrasonic_48k")
                else:
                    self.assertEqual(nyq_v, "observable_audible_or_speech_band")
            else:
                self.assertFalse(perm)
                self.assertEqual(nyq_v, "rejected_above_nyquist_or_zero_freq")

    def test_23_exhaustive_mm6_nano_banana_and_flowy_reduced_motion_thermal_clamp(
        self,
    ) -> None:
        surfaces = ("nano_banana_chronometer", "flowy_kinetic_chronometer")
        for surf, red_mot, thermal, req_w in itertools.product(
            surfaces, (False, True), (0, 1, 2, 3, 4), (0, 600, 1800, 3142, 5000)
        ):
            expected_w = 0 if (red_mot or thermal >= 2) else min(req_w, 3142)
            ok, dec, clamped, mode = py_evaluate_mm6_kinetic_chronometer(
                surf, red_mot, thermal, req_w, expected_w
            )
            self.assertTrue(ok)
            self.assertEqual(clamped, expected_w)
            self.assertLessEqual(clamped, 3142)
            if red_mot or thermal >= 2:
                self.assertEqual(clamped, 0)
                self.assertEqual(mode, "static_archival_engraving")
                self.assertEqual(dec, "permitted_static_archival_engraving")
                bad_ok, bad_dec, _, _ = py_evaluate_mm6_kinetic_chronometer(
                    surf, red_mot, thermal, req_w, 1
                )
                self.assertFalse(bad_ok)
                self.assertEqual(bad_dec, "blocked_reduced_motion_or_thermal_violation")

    def test_24_exhaustive_master_mm_u_single_hazard_fail_closed_dominance(self) -> None:
        def eval_master(
            stt_slot: str = "whisper_tiny_q5_0",
            stt_b: int = WHISPER_TINY_Q5_0_BYTES,
            sha_ok: bool = True,
            dg: str = "dg3",
            companion: str = "qwen35_0_8b_q4_k_m",
            kv: str = "gsq_q4_0",
            llm_thermal: int = 0,
            req_loops: int = 1,
            packs: int = 16,
            rank: int = 8,
            soup_b: int = 4_194_304,
            b08: int = 984,
            alpha: int = 428,
            collisions: int = 0,
            audio_p: bool = True,
            speech_prob: int = 780,
            vision_p: bool = True,
            strip: bool = False,
            sink: str = "read_only_local_ui",
            confirm: bool = False,
            hw_dg: str = "dg3",
            has_nfc: bool = True,
            checkin: str = "nfc_ndef",
            sr_hz: int = 48_000,
            freq_hz: int = 19_500,
            surface: str = "nano_banana_chronometer",
            reduce_motion: bool = False,
            wait_thermal: int = 0,
            req_omega: int = 1200,
            claimed_omega: int = 1200,
        ) -> bool:
            mm1 = py_evaluate_mm1_calm_launch_dsp(
                stt_slot,
                "all_three_verified_onnx_heads",
                FG270M_BYTES,
                MIRAGE_UI_51M_BYTES,
                stt_b,
                SILERO_VAD_V5_BYTES,
                ONNX_DSP_HEAD1_BYTES,
                ONNX_DSP_HEAD2_BYTES,
                ONNX_DSP_HEAD3_BYTES,
                sha_ok,
            )[0]
            co, paged, _, _, _, _ = py_evaluate_mm2_dual_llm(
                dg, companion, kv, llm_thermal, req_loops
            )
            mm3 = py_evaluate_mm3_lora_soup(
                packs, rank, soup_b, b08, alpha, 42, 48, 20, 24, collisions
            )[0]
            mm4 = py_evaluate_mm4_multimodal(
                "clean_trusted", audio_p, speech_prob, vision_p, strip, sink, confirm
            )[0]
            mm5 = py_evaluate_mm5_hardware_nyquist(
                hw_dg, has_nfc, checkin, sr_hz, freq_hz
            )[0]
            mm6 = py_evaluate_mm6_kinetic_chronometer(
                surface, reduce_motion, wait_thermal, req_omega, claimed_omega
            )[0]
            return (
                mm1
                and (co or paged)
                and mm3
                and mm4
                and mm5
                and mm6
                and (llm_thermal == wait_thermal)
            )

        self.assertTrue(eval_master())
        self.assertTrue(
            eval_master(
                stt_slot="moonshine_tiny_onnx_int8",
                stt_b=MOONSHINE_TINY_INT8_BYTES,
                dg="dg5",
                companion="ouro_1_4b_qat_hawq",
                kv="turboquant_k3v2",
                llm_thermal=2,
                req_loops=2,
                speech_prob=120,
                vision_p=False,
                sink="private_vault_l3",
                hw_dg="dg5",
                has_nfc=False,
                checkin="optical_qr",
                sr_hz=16_000,
                freq_hz=3400,
                surface="flowy_kinetic_chronometer",
                reduce_motion=True,
                wait_thermal=2,
                claimed_omega=0,
            )
        )

        for hazard in (
            {"stt_slot": "custom_pinned_stt", "stt_b": 57_870_000},
            {"sha_ok": False},
            {"kv": "f16"},
            {"kv": "bf16"},
            {"kv": "q8_0"},
            {"llm_thermal": 4, "wait_thermal": 4, "claimed_omega": 0},
            {
                "companion": "ouro_1_4b_qat_hawq",
                "llm_thermal": 2,
                "req_loops": 3,
                "wait_thermal": 2,
                "claimed_omega": 0,
            },
            {"packs": 15},
            {"rank": 16},
            {"soup_b": 8_388_609},
            {"b08": 969},
            {"alpha": 364},
            {"alpha": 491},
            {"collisions": 1},
            {"strip": True},
            {"sink": "private_vault_l3"},
            {"sink": "local_state_write", "confirm": False},
            {"sink": "network_egress_call", "confirm": False},
            {"hw_dg": "dg4", "has_nfc": False, "checkin": "nfc_ndef"},
            {"hw_dg": "dg5", "has_nfc": True, "checkin": "nfc_ndef"},
            {"sr_hz": 16_000, "freq_hz": 18_000},
            {"sr_hz": 44_100, "freq_hz": 19_500},
            {"reduce_motion": True, "claimed_omega": 1},
            {"llm_thermal": 2, "wait_thermal": 2, "claimed_omega": 600},
            {"llm_thermal": 1, "wait_thermal": 0},
        ):
            self.assertFalse(eval_master(**hazard), f"hazard did not fail closed: {hazard}")

    def test_25_zero_fstring_backslashes_and_stdlib_only_imports(self) -> None:
        this_file = pathlib.Path(__file__).resolve()
        src = this_file.read_text(encoding="utf-8")
        tree = ast.parse(src, filename=str(this_file))

        # Check Python < 3.12 compatibility: zero backslashes inside JoinedStr FormattedValue spans
        lines = src.splitlines()
        for node in ast.walk(tree):
            if isinstance(node, ast.FormattedValue):
                if (
                    node.lineno == node.end_lineno
                    and node.col_offset is not None
                    and node.end_col_offset is not None
                ):
                    expr_slice = lines[node.lineno - 1][
                        node.col_offset : node.end_col_offset
                    ]
                    self.assertNotIn(
                        "\\",
                        expr_slice,
                        f"f-string expression contains backslash: {expr_slice}",
                    )

        allowed_stdlib = {
            "__future__",
            "ast",
            "itertools",
            "json",
            "os",
            "pathlib",
            "re",
            "shutil",
            "subprocess",
            "sys",
            "tempfile",
            "typing",
            "unittest",
            "audit_privacy_preservation_redteam",
        }
        for node in ast.walk(tree):
            if isinstance(node, ast.Import):
                for alias in node.names:
                    root_mod = alias.name.split(".")[0]
                    self.assertIn(root_mod, allowed_stdlib)
            elif isinstance(node, ast.ImportFrom) and node.module:
                root_mod = node.module.split(".")[0]
                self.assertIn(root_mod, allowed_stdlib)


if __name__ == "__main__":
    unittest.main()
