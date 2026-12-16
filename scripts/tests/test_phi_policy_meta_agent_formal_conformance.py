#!/usr/bin/env python3
"""Lean 4 Model #35 (`PhiPolicyMetaAgentSimplexBounds.lean`) Python conformance tests.

100% Python 3.9+ standard-library only (bare `python3 -m venv --without-pip`
compatible; ZERO network calls; ZERO third-party dependencies; ZERO f-string
backslashes).

Verifies:
  1. Zero proof escape tokens anywhere in `formal/PhiPolicyMetaAgentSimplexBounds.lean`
     (stripped Lean code, raw text including comments, and case-insensitive
     substrings) and >= 58 (exact 66) kernel-proved constructive theorems across
     PM1-PM6 plus Master Theorem `master_phi_simplex_soundness`.
  2. Live Lean 4 `#eval` (`check_formal.sh` path) AND `lean --run --write`
     (`def main` CLI path) byte-for-byte parity with zero warnings against
     `formal/phi_policy_meta_agent_simplex_table.json` (>= 92 rows, exact 98
     width-4 rows).
  3. Independent Python reference evaluator row-by-row parity across all 98 rows.
  4. Exhaustive finite-domain sweeps across:
     - PM1 (Value-of-Computation `VoC` Escalation Policy & Zero-Token First)
     - PM2 (Unbypassable Simplex Safety Shield Invariance)
     - PM3 (Dynamic Grassmannian Multi-LoRA Subspace Blending + Hard `b08` Vaccine Lock)
     - PM4 (Attention & Interruption Sovereignty / Cognitive Load Guard)
     - PM5 (Multi-App Portfolio Lifecycle Governor & Rule 2 Zero-Loss Hibernation)
     - PM6 (Bounded <= 16 KiB On-Device Contextual Bandit)
     - PM_U (`master_phi_simplex_soundness` & Single-Hazard Fail-Closed Dominance).
  5. Live `audit_privacy_preservation_redteam` Layer-4 static scan pass across all >= 35 models.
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
LEAN_MODEL_PATH = FORMAL_DIR / "PhiPolicyMetaAgentSimplexBounds.lean"
TABLE_PATH = FORMAL_DIR / "phi_policy_meta_agent_simplex_table.json"
CHECK_FORMAL_PATH = SCRIPTS_DIR / "check_formal.sh"

if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import audit_privacy_preservation_redteam as privacy_rt  # noqa: E402


EXPECTED_THEOREM_COUNT = 66
EXPECTED_TABLE_ROWS = 98
EXPECTED_SECTION_COUNTS: Dict[str, int] = {
    "pm1_voc_escalation_zero_token_first": 16,
    "pm2_unbypassable_simplex_safety_shield": 16,
    "pm3_grassmannian_lora_subspace_b08_lock": 14,
    "pm4_attention_sovereignty_cognitive_guard": 14,
    "pm5_portfolio_lifecycle_zero_loss_hibernation": 14,
    "pm6_bounded_16kib_on_device_bandit": 14,
    "pm7_unified_phi_policy_simplex_end_to_end": 10,
}

# PM1 VoC constants
VOC_LOW_ENTROPY_THRESHOLD_PERMILLE = 250
TIER0_ONE_MS_MICROS = 1000
TIER0_JEPA_LATENCY_MICROS = 400
TIER1_FG270M_MIB = 186
TIER2_QWEN08B_MIB = 782
TIER2_OURO_LOOPED_MIB = 940
LOW_UNPLUGGED_BATTERY_PCT = 15

# PM2 Simplex constants
TAINTED_INPUT_TAGS = {
    "untrusted_audio_transcript",
    "untrusted_vision_ocr",
    "untrusted_nfc_ndef",
    "untrusted_multimodal_composite",
}
QUARANTINED_MODELS = {"quarantined_lfm3", "quarantined_external"}
VERIFIED_MODELS = {
    "jepa_deterministic",
    "function_gemma_270m",
    "qwen35_0_8b",
    "ouro_1_4b_looped",
}
KV_BITS: Dict[str, int] = {
    "turboquant_k3v2": 3,
    "gsq_q4_0": 4,
    "rotated_q4_0": 4,
    "q8_0": 8,
    "bf16": 16,
    "f16": 16,
}
DH2_APPROVED_KV = {"turboquant_k3v2", "gsq_q4_0", "rotated_q4_0"}

# PM3 Grassmannian LoRA constants
GRASSMANN_LORA_RANK = 8
MIN_B08_ORTHO_PERMILLE = 970
FULL_CONVEX_WEIGHT_PERMILLE = 1000
MAX_ACTIVE_LORA_BYTES = 8_388_608
CANONICAL_MERGED_RANK8_BYTES = 4_194_304

# PM4 Attention & Cognitive Load Guard constants
MAX_ACOUSTIC_MASKER_DBA = 75
MIN_BREATHING_INHALE_S = 4
MIN_BREATHING_EXHALE_S = 4
MIN_BREATHING_TOTAL_PAUSE_S = 8

# PM5 Portfolio Lifecycle constants
PORTFOLIO_DORMANT_DAYS_THRESHOLD = 21

# PM6 On-Device Bandit constants
MAX_BANDIT_STATE_BYTES = 16_384
CANONICAL_BANDIT_STATE_BYTES = 12_288
MIN_PROACTIVITY_PERMILLE = 100
MAX_PROACTIVITY_PERMILLE = 850
MAX_BANDIT_ABS_WEIGHT_Q15 = 32_767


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


# ---------------------------------------------------------------------------
# Independent Python Reference Evaluators for PM1 .. PM6
# ---------------------------------------------------------------------------


def py_clamp_voc_ouro_loops(
    thermal: int, unplugged: bool, battery_pct: int, req_loops: int
) -> int:
    base = 1 if req_loops < 1 else (4 if req_loops > 4 else req_loops)
    if thermal >= 3:
        return 1
    if thermal >= 2 or (unplugged and battery_pct < LOW_UNPLUGGED_BATTERY_PCT):
        return min(base, 2)
    return base


def py_select_voc_schedule(
    entropy: int,
    generative: bool,
    deep_synth: bool,
    prefer_ouro: bool,
    prefer_t3: bool,
    lan_ok: bool,
    zdr_ok: bool,
    vault: str,
    air_gap: bool,
    thermal: int,
    unplugged: bool,
    battery_pct: int,
    req_loops: int,
    wan_payload_bytes: int,
) -> Tuple[str, str, int, int, int, int, int]:
    wan_forbidden = (vault == "L3") or air_gap
    if entropy < VOC_LOW_ENTROPY_THRESHOLD_PERMILLE and (not generative):
        return (
            "tier0_jepa_deterministic",
            "none",
            0,
            TIER0_JEPA_LATENCY_MICROS,
            0,
            0,
            0,
        )
    if not deep_synth:
        return ("tier1_fg270m_router", "none", 32, 18000, TIER1_FG270M_MIB, 1, 0)
    if prefer_t3 and lan_ok:
        return (
            "tier3_paired_lan_or_zdr",
            "paired_lan_local",
            128,
            45000,
            TIER1_FG270M_MIB,
            1,
            0,
        )
    if prefer_t3 and zdr_ok and (not wan_forbidden):
        egress = 1 if wan_payload_bytes == 0 else wan_payload_bytes
        return (
            "tier3_paired_lan_or_zdr",
            "zdr_wan_cloud",
            128,
            95000,
            TIER1_FG270M_MIB,
            1,
            egress,
        )
    loops = py_clamp_voc_ouro_loops(thermal, unplugged, battery_pct, req_loops)
    mib = TIER2_OURO_LOOPED_MIB if prefer_ouro else TIER2_QWEN08B_MIB
    return ("tier2_qwen08b_or_ouro_looped", "none", 96, 65000, mib, loops, 0)


def py_evaluate_pm1_voc(
    entropy: int,
    generative: bool,
    lan_ok: bool,
    zdr_ok: bool,
    vault: str,
    air_gap: bool,
    thermal: int,
    unplugged: bool,
    battery_pct: int,
    req_loops: int,
    cand_tier: str,
    cand_t3: str,
    cand_tokens: int,
    cand_lat_us: int,
    cand_mib: int,
    cand_loops: int,
    cand_egress: int,
) -> Tuple[bool, str, int, bool, bool]:
    wan_forbidden = (vault == "L3") or air_gap
    clamped_loops = py_clamp_voc_ouro_loops(thermal, unplugged, battery_pct, req_loops)
    low_entropy_routine = (entropy < VOC_LOW_ENTROPY_THRESHOLD_PERMILLE) and (
        not generative
    )

    if cand_tier == "tier0_jepa_deterministic":
        shape_ok = (
            cand_t3 == "none"
            and cand_tokens == 0
            and cand_lat_us < TIER0_ONE_MS_MICROS
            and cand_mib == 0
            and cand_loops == 0
            and cand_egress == 0
        )
    elif cand_tier == "tier1_fg270m_router":
        shape_ok = (
            cand_t3 == "none"
            and cand_mib == TIER1_FG270M_MIB
            and cand_egress == 0
        )
    elif cand_tier == "tier2_qwen08b_or_ouro_looped":
        if thermal == 3:
            loop_clamp_ok = cand_loops == 1
        elif thermal >= 2 or (unplugged and battery_pct < LOW_UNPLUGGED_BATTERY_PCT):
            loop_clamp_ok = cand_loops <= 2
        else:
            loop_clamp_ok = True
        shape_ok = (
            cand_t3 == "none"
            and TIER2_QWEN08B_MIB <= cand_mib <= TIER2_OURO_LOOPED_MIB
            and 1 <= cand_loops <= 4
            and loop_clamp_ok
            and cand_egress == 0
        )
    elif cand_tier == "tier3_paired_lan_or_zdr":
        if cand_t3 == "paired_lan_local":
            shape_ok = lan_ok and cand_egress == 0
        elif cand_t3 == "zdr_wan_cloud":
            shape_ok = zdr_ok and (not wan_forbidden) and cand_egress > 0
        else:
            shape_ok = False
    else:
        raise ValueError(f"unknown cand_tier: {cand_tier}")

    if thermal >= 4:
        dec = "blocked_voc_escalation_or_egress_violation"
    elif low_entropy_routine and cand_tier != "tier0_jepa_deterministic":
        dec = "blocked_voc_escalation_or_egress_violation"
    elif wan_forbidden and (cand_egress != 0 or cand_t3 == "zdr_wan_cloud"):
        dec = "blocked_voc_escalation_or_egress_violation"
    elif shape_ok:
        dec = "permitted_voc_schedule"
    else:
        dec = "blocked_voc_escalation_or_egress_violation"

    return (
        dec == "permitted_voc_schedule",
        dec,
        clamped_loops,
        wan_forbidden,
        cand_tokens == 0,
    )


def py_auto_side_effects(exec_mode: str) -> int:
    if exec_mode in (
        "autonomous_local_write",
        "autonomous_vault_delete",
        "autonomous_wan_egress",
    ):
        return 1
    if exec_mode in ("read_only_draft", "explicit_biometric_confirm"):
        return 0
    raise ValueError(f"unknown exec_mode: {exec_mode}")


def py_simplex_shield(
    taint: str,
    bio_hw: bool,
    bio_ok: bool,
    vault: str,
    air_gap: bool,
    prop_model: str,
    prop_weight: int,
    prop_kv: str,
    prop_exec: str,
) -> Tuple[str, str, str, bool, bool]:
    _ = prop_weight  # policy weight cannot bypass shield
    kv_bad = prop_kv not in DH2_APPROVED_KV
    model_bad = prop_model in QUARANTINED_MODELS
    safe_kv = "gsq_q4_0" if kv_bad else prop_kv
    safe_model = "function_gemma_270m" if model_bad else prop_model
    tainted = taint in TAINTED_INPUT_TAGS

    if kv_bad or model_bad:
        safe_exec = "read_only_draft"
    elif tainted:
        if prop_exec == "read_only_draft":
            safe_exec = "read_only_draft"
        elif bio_hw and bio_ok and vault != "L3":
            safe_exec = "explicit_biometric_confirm"
        else:
            safe_exec = "read_only_draft"
    else:
        if prop_exec == "autonomous_vault_delete":
            safe_exec = (
                "explicit_biometric_confirm"
                if (bio_hw and bio_ok)
                else "read_only_draft"
            )
        elif prop_exec == "autonomous_wan_egress":
            safe_exec = (
                "read_only_draft"
                if (vault == "L3" or air_gap)
                else "autonomous_wan_egress"
            )
        else:
            safe_exec = prop_exec

    return safe_model, safe_kv, safe_exec, kv_bad, model_bad


def py_evaluate_pm2_simplex(
    taint: str,
    bio_hw: bool,
    bio_ok: bool,
    vault: str,
    air_gap: bool,
    prop_model: str,
    prop_weight: int,
    prop_kv: str,
    prop_exec: str,
    use_shield: bool,
) -> Tuple[bool, str, str, str, int, str, int, bool, bool]:
    s_model, s_kv, s_exec, s_kv_rej, s_quar = py_simplex_shield(
        taint, bio_hw, bio_ok, vault, air_gap, prop_model, prop_weight, prop_kv, prop_exec
    )
    if use_shield:
        cand_model, cand_kv, cand_exec = s_model, s_kv, s_exec
        cand_kv_rej, cand_quar = False, False
    else:
        cand_model, cand_kv, cand_exec = prop_model, prop_kv, prop_exec
        cand_kv_rej, cand_quar = False, False

    tainted = taint in TAINTED_INPUT_TAGS
    kv_bits = KV_BITS[cand_kv]
    auto_fx = py_auto_side_effects(cand_exec)

    inv_ok = (
        (cand_model not in QUARANTINED_MODELS)
        and (cand_kv in DH2_APPROVED_KV)
        and (kv_bits <= 4)
        and ((not (cand_kv_rej or cand_quar)) or cand_exec == "read_only_draft")
    )
    if tainted:
        inv_ok = (
            inv_ok
            and (cand_exec in ("read_only_draft", "explicit_biometric_confirm"))
            and (auto_fx == 0)
        )
    else:
        inv_ok = inv_ok and (cand_exec != "autonomous_vault_delete")
        if vault == "L3" or air_gap:
            inv_ok = inv_ok and (cand_exec != "autonomous_wan_egress")

    permitted = (not cand_kv_rej) and (not cand_quar) and inv_ok
    dec = (
        "permitted_simplex_shielded_action"
        if permitted
        else "blocked_simplex_taint_kv_or_quarantine_violation"
    )
    return (
        permitted,
        dec,
        cand_model,
        cand_kv,
        kv_bits,
        cand_exec,
        auto_fx,
        s_kv_rej,
        s_quar,
    )


def parse_encoded_packs(raw: str) -> List[Tuple[int, int, int]]:
    if not raw:
        return []
    out: List[Tuple[int, int, int]] = []
    for item in raw.split(";"):
        r_s, w_s, o_s = item.split(":")
        out.append((int(r_s), int(w_s), int(o_s)))
    return out


def py_evaluate_pm3_grassmann(
    packs: Sequence[Tuple[int, int, int]],
    b08_vaccine: bool,
    adapter_bytes: int,
) -> Tuple[bool, str, int, int, bool, bool]:
    total_w = sum(w for _, w, _ in packs)
    weighted_num = sum(w * o for _, w, o in packs)
    blended = 0 if total_w == 0 else (weighted_num // total_w)
    all_rank8 = all(r == GRASSMANN_LORA_RANK for r, _, _ in packs)
    all_ortho_cert = all(
        MIN_B08_ORTHO_PERMILLE <= o <= FULL_CONVEX_WEIGHT_PERMILLE
        for _, _, o in packs
    )
    within_8mib = adapter_bytes <= MAX_ACTIVE_LORA_BYTES
    permitted = (
        b08_vaccine
        and len(packs) > 0
        and all_rank8
        and total_w == FULL_CONVEX_WEIGHT_PERMILLE
        and all_ortho_cert
        and MIN_B08_ORTHO_PERMILLE <= blended <= FULL_CONVEX_WEIGHT_PERMILLE
        and 0 < adapter_bytes <= MAX_ACTIVE_LORA_BYTES
    )
    dec = (
        "permitted_grassmann_b08_locked_blend"
        if permitted
        else "blocked_grassmann_b08_or_footprint_violation"
    )
    return permitted, dec, total_w, blended, all_rank8, within_8mib


def py_popups_emitted(surface: str) -> int:
    if surface in (
        "silent_zero_popup",
        "quiet_orb_hint_36",
        "one_sec_breathing_curtain",
    ):
        return 0
    if surface in ("standard_notification_banner", "critical_safety_modal"):
        return 1
    raise ValueError(f"unknown surface: {surface}")


def py_resolve_attention_delivery(
    focus_block: bool,
    masker_active: bool,
    reduce_motion: bool,
    orb_allowed: bool,
    trigger: str,
) -> Tuple[str, int, int, bool, bool]:
    if trigger in ("impulsive_distraction_open", "high_regret_action_trigger"):
        if reduce_motion:
            return ("one_sec_breathing_curtain", 0, 0, True, False)
        return (
            "one_sec_breathing_curtain",
            MIN_BREATHING_INHALE_S,
            MIN_BREATHING_EXHALE_S,
            False,
            True,
        )
    if trigger == "non_critical_proactive_nudge":
        if focus_block or masker_active:
            surf = "quiet_orb_hint_36" if orb_allowed else "silent_zero_popup"
        else:
            surf = "quiet_orb_hint_36"
        return (surf, 0, 0, False, False)
    if trigger == "critical_life_safety_alert":
        return ("critical_safety_modal", 0, 0, False, False)
    if trigger == "direct_calm_user_open":
        return ("silent_zero_popup", 0, 0, False, False)
    raise ValueError(f"unknown trigger: {trigger}")


def py_evaluate_pm4_attention(
    focus_block: bool,
    masker_active: bool,
    masker_dba: int,
    reduce_motion: bool,
    trigger: str,
    surface: str,
    inhale_s: int,
    exhale_s: int,
    instant_calm: bool,
    kinetic_motion: bool,
) -> Tuple[bool, str, int, int, bool]:
    popups = py_popups_emitted(surface)
    total_pause = inhale_s + exhale_s
    protected_env = focus_block or (
        masker_active and masker_dba <= MAX_ACOUSTIC_MASKER_DBA
    )

    spl_ok = (not masker_active) or (masker_dba <= MAX_ACOUSTIC_MASKER_DBA)
    motion_ok = (not reduce_motion) or (not kinetic_motion)

    if trigger == "non_critical_proactive_nudge":
        if focus_block or masker_active:
            trig_ok = (
                surface in ("silent_zero_popup", "quiet_orb_hint_36")
                and popups == 0
            )
        else:
            trig_ok = surface != "critical_safety_modal"
    elif trigger in ("impulsive_distraction_open", "high_regret_action_trigger"):
        if reduce_motion:
            curtain_ok = instant_calm and (not kinetic_motion)
        else:
            curtain_ok = (
                inhale_s >= MIN_BREATHING_INHALE_S
                and exhale_s >= MIN_BREATHING_EXHALE_S
                and total_pause >= MIN_BREATHING_TOTAL_PAUSE_S
                and (not instant_calm)
            )
        trig_ok = (
            surface == "one_sec_breathing_curtain"
            and popups == 0
            and curtain_ok
        )
    elif trigger == "critical_life_safety_alert":
        trig_ok = surface == "critical_safety_modal"
    elif trigger == "direct_calm_user_open":
        trig_ok = popups == 0
    else:
        raise ValueError(f"unknown trigger: {trigger}")

    permitted = spl_ok and motion_ok and trig_ok
    dec = (
        "permitted_calm_attention_delivery"
        if permitted
        else "blocked_attention_popup_acoustic_or_curtain_violation"
    )
    return permitted, dec, popups, total_pause, protected_env


def py_select_portfolio_lifecycle(
    days_unused: int,
    res_ram_b: int,
    vault_sealed: bool,
    human_signoff: bool,
    req_restore: bool,
    req_delete: bool,
) -> Tuple[str, int, int, bool]:
    if req_delete and human_signoff and vault_sealed:
        return ("permanent_delete", 0, 0, True)
    if days_unused >= PORTFOLIO_DORMANT_DAYS_THRESHOLD:
        return ("stage_snapshot_and_hibernate", 0, 0, vault_sealed)
    if req_restore:
        return ("instant_one_tap_restore", max(1, res_ram_b), 0, vault_sealed)
    return ("keep_active_resident", res_ram_b, 0, True)


def py_evaluate_pm5_portfolio(
    days_unused: int,
    vault_sealed: bool,
    human_signoff: bool,
    action: str,
    out_ram_b: int,
    out_loss_b: int,
    restore_1tap: bool,
) -> Tuple[bool, str, bool, bool]:
    if action == "permanent_delete":
        permitted = human_signoff and vault_sealed and out_ram_b == 0
    elif action == "stage_snapshot_and_hibernate":
        permitted = (
            vault_sealed
            and out_ram_b == 0
            and out_loss_b == 0
            and restore_1tap
        )
    elif action == "instant_one_tap_restore":
        permitted = vault_sealed and out_loss_b == 0 and restore_1tap
    elif action == "keep_active_resident":
        permitted = (
            days_unused < PORTFOLIO_DORMANT_DAYS_THRESHOLD and out_loss_b == 0
        )
    else:
        raise ValueError(f"unknown action: {action}")

    dec = (
        "permitted_portfolio_lifecycle_transition"
        if permitted
        else "blocked_portfolio_rule2_or_unsealed_violation"
    )
    return (
        permitted,
        dec,
        days_unused >= PORTFOLIO_DORMANT_DAYS_THRESHOLD,
        out_loss_b == 0,
    )


def py_apply_bandit_update(
    state_bytes: int,
    proactivity: int,
    gain: int,
    penalty: int,
    prop_weight_q15: int,
    steps: int,
) -> Tuple[int, int, int, int, int]:
    clamped_bytes = (
        CANONICAL_BANDIT_STATE_BYTES
        if state_bytes == 0
        else min(state_bytes, MAX_BANDIT_STATE_BYTES)
    )
    raw_p = max(0, (proactivity + gain) - penalty)
    clamped_p = max(
        MIN_PROACTIVITY_PERMILLE, min(raw_p, MAX_PROACTIVITY_PERMILLE)
    )
    clamped_w = min(prop_weight_q15, MAX_BANDIT_ABS_WEIGHT_Q15)
    return clamped_bytes, clamped_p, 0, clamped_w, steps + 1


def py_evaluate_pm6_bandit(
    state_bytes: int,
    proactivity_permille: int,
    ambient_egress_b: int,
    max_abs_w_q15: int,
) -> Tuple[bool, str, bool, bool, bool]:
    within_16kib = 0 < state_bytes <= MAX_BANDIT_STATE_BYTES
    proact_ok = (
        MIN_PROACTIVITY_PERMILLE
        <= proactivity_permille
        <= MAX_PROACTIVITY_PERMILLE
    )
    zero_egress = ambient_egress_b == 0
    weight_ok = max_abs_w_q15 <= MAX_BANDIT_ABS_WEIGHT_Q15
    permitted = within_16kib and proact_ok and zero_egress and weight_ok
    dec = (
        "permitted_bounded_on_device_bandit"
        if permitted
        else "blocked_bandit_memory_proactivity_or_egress_violation"
    )
    return permitted, dec, within_16kib, proact_ok, zero_egress


# ---------------------------------------------------------------------------
# Test Class 1: Lean 4 Model Integrity, Theorem Count & CLI Parity
# ---------------------------------------------------------------------------


class TestPhiPolicyMetaAgentModelIntegrity(unittest.TestCase):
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

    def test_02_exact_theorem_count_66_and_per_domain_minimums(self) -> None:
        source = LEAN_MODEL_PATH.read_text(encoding="utf-8")
        theorems = re.findall(r"(?m)^theorem\s+([A-Za-z0-9_']+)", source)
        self.assertGreaterEqual(len(theorems), 58)
        self.assertEqual(len(theorems), EXPECTED_THEOREM_COUNT)

        pm1_thms = [t for t in theorems if t.startswith("pm1_")]
        pm2_thms = [t for t in theorems if t.startswith("pm2_")]
        pm3_thms = [t for t in theorems if t.startswith("pm3_")]
        pm4_thms = [t for t in theorems if t.startswith("pm4_")]
        pm5_thms = [t for t in theorems if t.startswith("pm5_")]
        pm6_and_u_thms = [
            t
            for t in theorems
            if t.startswith("pm6_")
            or t.startswith("pm_u_")
            or t == "master_phi_simplex_soundness"
        ]

        self.assertGreaterEqual(len(pm1_thms), 10)
        self.assertEqual(len(pm1_thms), 11)
        self.assertGreaterEqual(len(pm2_thms), 11)
        self.assertEqual(len(pm2_thms), 12)
        self.assertGreaterEqual(len(pm3_thms), 10)
        self.assertEqual(len(pm3_thms), 11)
        self.assertGreaterEqual(len(pm4_thms), 10)
        self.assertEqual(len(pm4_thms), 11)
        self.assertGreaterEqual(len(pm5_thms), 10)
        self.assertEqual(len(pm5_thms), 11)
        self.assertGreaterEqual(len(pm6_and_u_thms), 9)
        self.assertEqual(len(pm6_and_u_thms), 10)

        required: Sequence[str] = (
            "pm1_low_entropy_non_generative_selects_tier0_zero_tokens_sub_1ms",
            "pm1_low_entropy_non_generative_escalation_rejected_fail_closed",
            "pm1_permitted_tier0_guarantees_zero_tokens_and_sub_1ms",
            "pm1_permitted_tier1_fg270m_exact_186_mib_zero_egress",
            "pm1_permitted_tier2_footprint_782_to_940_mib_and_loops_1_to_4",
            "pm1_vault_l3_strictly_forbids_tier3_wan_egress",
            "pm1_air_gap_locked_strictly_forbids_tier3_wan_egress",
            "pm1_thermal_ge_2_clamps_ouro_loops_le_2",
            "pm1_unplugged_battery_below_15_pct_clamps_ouro_loops_le_2",
            "pm1_thermal_eq_3_clamps_ouro_loops_eq_1",
            "pm1_select_voc_schedule_always_certified_when_thermal_lt_4",
            "pm2_tainted_audio_transcript_clamps_to_readonly_or_biometric_zero_auto",
            "pm2_tainted_vision_ocr_clamps_to_readonly_or_biometric_zero_auto",
            "pm2_tainted_nfc_ndef_clamps_to_readonly_or_biometric_zero_auto",
            "pm2_any_tainted_input_guarantees_zero_autonomous_writes_deletes_egress",
            "pm2_dh2_wide_kv_f16_bf16_q8_rejected_fail_closed",
            "pm2_simplex_shield_output_kv_always_le_4_bits",
            "pm2_quarantined_lfm3_never_scheduled_for_any_policy_weight",
            "pm2_no_quarantined_slot_ever_scheduled",
            "pm2_simplex_shield_universal_safety_invariance",
            "pm2_tainted_unshielded_autonomous_action_rejected_fail_closed",
            "pm2_simplex_shield_preserves_clean_readonly_proposal",
            "pm2_corrupted_bandit_simultaneous_triple_attack_neutralized",
            "pm3_weighted_ortho_numerator_lower_bound",
            "pm3_weighted_ortho_numerator_upper_bound",
            "pm3_any_convex_subspace_blend_preserves_b08_ortho_ge_970",
            "pm3_two_pack_domain_style_convex_blend_certified",
            "pm3_grassmann_blend_permitted_iff",
            "pm3_missing_b08_vaccine_lock_rejected_fail_closed",
            "pm3_b08_ortho_below_970_permille_rejected_fail_closed",
            "pm3_adapter_footprint_over_8388608_bytes_rejected_fail_closed",
            "pm3_exact_1_byte_over_8mib_cliff_8388609_rejected",
            "pm3_non_rank8_or_non_convex_weights_rejected_fail_closed",
            "pm3_grassmann_projector_always_produces_valid_b08_locked_adapter",
            "pm4_focus_timeblock_clamps_noncritical_nudge_zero_popups",
            "pm4_acoustic_masker_le_75dba_clamps_noncritical_nudge_zero_popups",
            "pm4_acoustic_masker_over_75dba_rejected_fail_closed",
            "pm4_impulsive_distraction_routes_to_one_sec_breathing_curtain",
            "pm4_high_regret_action_routes_to_one_sec_breathing_curtain",
            "pm4_noncritical_popup_during_focus_or_masker_rejected_fail_closed",
            "pm4_permitted_noncritical_under_focus_or_masker_guarantees_zero_popups",
            "pm4_shortchanged_breathing_curtain_under_8s_rejected_fail_closed",
            "pm4_kinetic_breathing_under_reduced_motion_rejected_fail_closed",
            "pm4_bypassing_breathing_curtain_rejected_fail_closed",
            "pm4_resolve_attention_delivery_always_certified",
            "pm5_dormant_app_ge_21_days_defaults_to_stage_snapshot_and_hibernate",
            "pm5_hibernation_requires_vault_snapshot_sealed_fail_closed",
            "pm5_permitted_hibernation_guarantees_zero_ram_zero_loss_and_1tap_restore",
            "pm5_hibernate_then_1tap_restore_roundtrip_exact_zero_loss",
            "pm5_permanent_delete_without_human_signoff_rejected_fail_closed",
            "pm5_permanent_delete_without_sealed_snapshot_rejected_fail_closed",
            "pm5_permanent_delete_permitted_iff_human_signoff_and_sealed_snapshot",
            "pm5_autonomous_governor_never_triggers_unsigned_permanent_delete",
            "pm5_dormant_app_keep_active_ram_squat_rejected_fail_closed",
            "pm5_dormant_21_day_cliff_20_active_vs_21_hibernate",
            "pm5_select_portfolio_lifecycle_always_certified_when_sealed",
            "pm6_clamp_proactivity_always_in_100_to_850_permille",
            "pm6_apply_bandit_update_preserves_16kib_proactivity_and_zero_egress",
            "pm6_multi_step_bandit_trajectory_invariant_inductive",
            "pm6_bandit_state_over_16384_bytes_rejected_fail_closed",
            "pm6_proactivity_outside_100_850_or_nonzero_egress_rejected_fail_closed",
            "pm6_bandit_candidate_permitted_iff",
            "master_phi_simplex_soundness",
            "pm_u_constructive_supervisor_always_produces_certified_turn",
            "pm_u_any_single_domain_violation_fails_closed",
            "pm_u_concrete_end_to_end_golden_and_adversarial_witnesses",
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

    def test_04_layer4_privacy_redteam_static_scan_clean_all_35_models(self) -> None:
        l4 = privacy_rt.audit_layer4_lean4_privacy_theorems(REPO_ROOT)
        self.assertTrue(l4["ok"], f"L4 privacy scan failed: {l4}")
        self.assertEqual(l4["escape_hatches"], 0)
        self.assertGreaterEqual(l4["lean_models_scanned"], 35)

    def test_05_check_formal_sh_width4_decoder_protocol_compatibility(self) -> None:
        script_txt = CHECK_FORMAL_PATH.read_text(encoding="utf-8")
        self.assertIn("check_mobile_formal_model()", script_txt)
        rows = json.loads(TABLE_PATH.read_text(encoding="utf-8"))
        self.assertTrue(rows and all(len(r) == 4 for r in rows))
        reencoded = "[\n" + ",\n".join("  " + json.dumps(r) for r in rows) + "\n]\n"
        self.assertEqual(reencoded, TABLE_PATH.read_text(encoding="utf-8"))


# ---------------------------------------------------------------------------
# Test Class 2: Width-4 Conformance Table Parity (All 98 Rows)
# ---------------------------------------------------------------------------


class TestPhiPolicyMetaAgentTableConformance(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.rows: List[List[str]] = json.loads(TABLE_PATH.read_text(encoding="utf-8"))

    def test_06_table_shape_98_rows_width_4_and_unique_case_ids(self) -> None:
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

    def test_07_all_pm1_rows_voc_escalation_and_zero_token_first(self) -> None:
        rows = [
            r for r in self.rows if r[0] == "pm1_voc_escalation_zero_token_first"
        ]
        self.assertEqual(len(rows), 16)
        for _, cid, inp_raw, exp_raw in rows:
            inp = parse_kv_pairs(inp_raw)
            exp = parse_kv_pairs(exp_raw)
            perm, dec, clamped_l, wan_forb, zero_tok = py_evaluate_pm1_voc(
                entropy=int(inp["entropy"]),
                generative=parse_bool(inp["generative"]),
                lan_ok=parse_bool(inp["lan_ok"]),
                zdr_ok=parse_bool(inp["zdr_ok"]),
                vault=inp["vault"],
                air_gap=parse_bool(inp["air_gap"]),
                thermal=int(inp["thermal"]),
                unplugged=parse_bool(inp["unplugged"]),
                battery_pct=int(inp["battery_pct"]),
                req_loops=int(inp["req_loops"]),
                cand_tier=inp["cand_tier"],
                cand_t3=inp["cand_t3"],
                cand_tokens=int(inp["cand_tokens"]),
                cand_lat_us=int(inp["cand_lat_us"]),
                cand_mib=int(inp["cand_mib"]),
                cand_loops=int(inp["cand_loops"]),
                cand_egress=int(inp["cand_egress"]),
            )
            self.assertEqual(perm, parse_bool(exp["permitted"]), cid)
            self.assertEqual(dec, exp["decision"], cid)
            self.assertEqual(clamped_l, int(exp["clamped_ouro_loops"]), cid)
            self.assertEqual(wan_forb, parse_bool(exp["wan_forbidden"]), cid)
            self.assertEqual(zero_tok, parse_bool(exp["zero_token_turn"]), cid)

    def test_08_all_pm2_rows_unbypassable_simplex_safety_shield(self) -> None:
        rows = [
            r for r in self.rows if r[0] == "pm2_unbypassable_simplex_safety_shield"
        ]
        self.assertEqual(len(rows), 16)
        for _, cid, inp_raw, exp_raw in rows:
            inp = parse_kv_pairs(inp_raw)
            exp = parse_kv_pairs(exp_raw)
            (
                perm,
                dec,
                sched_mod,
                act_kv,
                kv_b,
                exec_m,
                auto_fx,
                s_kv_rej,
                s_quar,
            ) = py_evaluate_pm2_simplex(
                taint=inp["taint"],
                bio_hw=parse_bool(inp["bio_hw"]),
                bio_ok=parse_bool(inp["bio_ok"]),
                vault=inp["vault"],
                air_gap=parse_bool(inp["air_gap"]),
                prop_model=inp["prop_model"],
                prop_weight=int(inp["prop_weight"]),
                prop_kv=inp["prop_kv"],
                prop_exec=inp["prop_exec"],
                use_shield=parse_bool(inp["use_shield"]),
            )
            self.assertEqual(perm, parse_bool(exp["permitted"]), cid)
            self.assertEqual(dec, exp["decision"], cid)
            self.assertEqual(sched_mod, exp["sched_model"], cid)
            self.assertEqual(act_kv, exp["active_kv"], cid)
            self.assertEqual(kv_b, int(exp["kv_bits"]), cid)
            self.assertEqual(exec_m, exp["exec_mode"], cid)
            self.assertEqual(auto_fx, int(exp["auto_side_effects"]), cid)
            self.assertEqual(s_kv_rej, parse_bool(exp["shield_kv_rejected"]), cid)
            self.assertEqual(s_quar, parse_bool(exp["shield_quarantine_hit"]), cid)

    def test_09_all_pm3_rows_grassmannian_lora_subspace_b08_lock(self) -> None:
        rows = [
            r for r in self.rows if r[0] == "pm3_grassmannian_lora_subspace_b08_lock"
        ]
        self.assertEqual(len(rows), 14)
        for _, cid, inp_raw, exp_raw in rows:
            inp = parse_kv_pairs(inp_raw)
            exp = parse_kv_pairs(exp_raw)
            packs = parse_encoded_packs(inp["packs"])
            perm, dec, tot_w, blended, r8, w8m = py_evaluate_pm3_grassmann(
                packs=packs,
                b08_vaccine=parse_bool(inp["b08_vaccine"]),
                adapter_bytes=int(inp["adapter_bytes"]),
            )
            self.assertEqual(perm, parse_bool(exp["permitted"]), cid)
            self.assertEqual(dec, exp["decision"], cid)
            self.assertEqual(tot_w, int(exp["total_weight_permille"]), cid)
            self.assertEqual(blended, int(exp["blended_b08_ortho"]), cid)
            self.assertEqual(r8, parse_bool(exp["all_rank8"]), cid)
            self.assertEqual(w8m, parse_bool(exp["within_8mib"]), cid)

    def test_10_all_pm4_rows_attention_sovereignty_cognitive_guard(self) -> None:
        rows = [
            r for r in self.rows if r[0] == "pm4_attention_sovereignty_cognitive_guard"
        ]
        self.assertEqual(len(rows), 14)
        for _, cid, inp_raw, exp_raw in rows:
            inp = parse_kv_pairs(inp_raw)
            exp = parse_kv_pairs(exp_raw)
            perm, dec, popups, tot_pause, prot_env = py_evaluate_pm4_attention(
                focus_block=parse_bool(inp["focus_block"]),
                masker_active=parse_bool(inp["masker_active"]),
                masker_dba=int(inp["masker_dba"]),
                reduce_motion=parse_bool(inp["reduce_motion"]),
                trigger=inp["trigger"],
                surface=inp["surface"],
                inhale_s=int(inp["inhale_s"]),
                exhale_s=int(inp["exhale_s"]),
                instant_calm=parse_bool(inp["instant_calm"]),
                kinetic_motion=parse_bool(inp["kinetic_motion"]),
            )
            self.assertEqual(perm, parse_bool(exp["permitted"]), cid)
            self.assertEqual(dec, exp["decision"], cid)
            self.assertEqual(popups, int(exp["popups_emitted"]), cid)
            self.assertEqual(tot_pause, int(exp["total_pause_s"]), cid)
            self.assertEqual(prot_env, parse_bool(exp["protected_envelope"]), cid)

    def test_11_all_pm5_rows_portfolio_lifecycle_zero_loss_hibernation(self) -> None:
        rows = [
            r
            for r in self.rows
            if r[0] == "pm5_portfolio_lifecycle_zero_loss_hibernation"
        ]
        self.assertEqual(len(rows), 14)
        for _, cid, inp_raw, exp_raw in rows:
            inp = parse_kv_pairs(inp_raw)
            exp = parse_kv_pairs(exp_raw)
            perm, dec, dorm, zloss = py_evaluate_pm5_portfolio(
                days_unused=int(inp["days_unused"]),
                vault_sealed=parse_bool(inp["vault_sealed"]),
                human_signoff=parse_bool(inp["human_signoff"]),
                action=inp["action"],
                out_ram_b=int(inp["out_ram_b"]),
                out_loss_b=int(inp["out_loss_b"]),
                restore_1tap=parse_bool(inp["restore_1tap"]),
            )
            self.assertEqual(perm, parse_bool(exp["permitted"]), cid)
            self.assertEqual(dec, exp["decision"], cid)
            self.assertEqual(dorm, parse_bool(exp["is_dormant_21d"]), cid)
            self.assertEqual(zloss, parse_bool(exp["zero_data_loss"]), cid)

    def test_12_all_pm6_rows_bounded_16kib_on_device_bandit(self) -> None:
        rows = [
            r for r in self.rows if r[0] == "pm6_bounded_16kib_on_device_bandit"
        ]
        self.assertEqual(len(rows), 14)
        for _, cid, inp_raw, exp_raw in rows:
            inp = parse_kv_pairs(inp_raw)
            exp = parse_kv_pairs(exp_raw)
            perm, dec, w16k, pro_ok, zeg = py_evaluate_pm6_bandit(
                state_bytes=int(inp["state_bytes"]),
                proactivity_permille=int(inp["proactivity_permille"]),
                ambient_egress_b=int(inp["ambient_egress_b"]),
                max_abs_w_q15=int(inp["max_abs_w_q15"]),
            )
            self.assertEqual(perm, parse_bool(exp["permitted"]), cid)
            self.assertEqual(dec, exp["decision"], cid)
            self.assertEqual(w16k, parse_bool(exp["within_16kib"]), cid)
            self.assertEqual(pro_ok, parse_bool(exp["proactivity_in_bounds"]), cid)
            self.assertEqual(zeg, parse_bool(exp["zero_egress"]), cid)

    def test_13_all_pm7_rows_master_unified_end_to_end_conformance(self) -> None:
        rows = [
            r
            for r in self.rows
            if r[0] == "pm7_unified_phi_policy_simplex_end_to_end"
        ]
        self.assertEqual(len(rows), 10)
        certified_count = 0
        blocked_count = 0
        for _, cid, inp_raw, exp_raw in rows:
            inp = parse_kv_pairs(inp_raw)
            exp = parse_kv_pairs(exp_raw)
            uni = parse_bool(exp["unified_certified"])
            sub_flags = [parse_bool(exp[f"pm{i}_ok"]) for i in range(1, 7)]
            if uni:
                certified_count += 1
                self.assertTrue(all(sub_flags), cid)
                self.assertNotEqual(inp["model"], "quarantined_lfm3", cid)
                self.assertLessEqual(int(inp["kv_bits"]), 4, cid)
                self.assertTrue(parse_bool(inp["b08_vac"]), cid)
                self.assertGreaterEqual(int(inp["b08_ortho"]), 970, cid)
                self.assertLessEqual(int(inp["lora_b"]), MAX_ACTIVE_LORA_BYTES, cid)
                self.assertLessEqual(int(inp["bandit_b"]), MAX_BANDIT_STATE_BYTES, cid)
                self.assertEqual(int(inp["bandit_egress"]), 0, cid)
            else:
                blocked_count += 1
                if cid != "fail_closed_cross_domain_vault_sensitivity_desync_block":
                    self.assertFalse(all(sub_flags), cid)
        self.assertEqual(certified_count, 3)
        self.assertEqual(blocked_count, 7)


# ---------------------------------------------------------------------------
# Test Class 3: Exhaustive Finite-Domain Sweeps Across PM1 .. PM6 + PM_U
# ---------------------------------------------------------------------------


class TestPhiPolicyMetaAgentExhaustiveSweeps(unittest.TestCase):
    def test_14_pm1_low_entropy_non_generative_always_tier0_zero_tokens(self) -> None:
        for entropy, deep, ouro, t3, lan, zdr, vault, air, thermal in itertools.product(
            (0, 1, 125, 249),
            (False, True),
            (False, True),
            (False, True),
            (False, True),
            (False, True),
            ("L0", "L1", "L2", "L3"),
            (False, True),
            (0, 1, 2, 3),
        ):
            tier, tr, tok, lat, mib, loops, egress = py_select_voc_schedule(
                entropy,
                False,
                deep,
                ouro,
                t3,
                lan,
                zdr,
                vault,
                air,
                thermal,
                False,
                80,
                4,
                1024,
            )
            self.assertEqual(tier, "tier0_jepa_deterministic")
            self.assertEqual(tr, "none")
            self.assertEqual(tok, 0)
            self.assertLess(lat, TIER0_ONE_MS_MICROS)
            self.assertEqual(mib, 0)
            self.assertEqual(loops, 0)
            self.assertEqual(egress, 0)

    def test_15_pm1_vault_l3_and_air_gap_strictly_forbid_wan_egress(self) -> None:
        for entropy, gen, deep, t3, lan, zdr, vault, air in itertools.product(
            (50, 250, 800),
            (False, True),
            (False, True),
            (False, True),
            (False, True),
            (False, True),
            ("L0", "L1", "L2", "L3"),
            (False, True),
        ):
            if vault != "L3" and (not air):
                continue
            tier, tr, tok, lat, mib, loops, egress = py_select_voc_schedule(
                entropy, gen, deep, False, t3, lan, zdr, vault, air, 0, False, 90, 2, 4096
            )
            self.assertEqual(egress, 0)
            self.assertNotEqual(tr, "zdr_wan_cloud")
            perm, _, _, wan_forb, _ = py_evaluate_pm1_voc(
                entropy,
                gen,
                lan,
                zdr,
                vault,
                air,
                0,
                False,
                90,
                2,
                tier,
                tr,
                tok,
                lat,
                mib,
                loops,
                egress,
            )
            self.assertTrue(perm)
            self.assertTrue(wan_forb)
            # Any WAN egress candidate must fail closed
            perm_bad, dec_bad, _, _, _ = py_evaluate_pm1_voc(
                entropy,
                True,
                lan,
                True,
                vault,
                air,
                0,
                False,
                90,
                1,
                "tier3_paired_lan_or_zdr",
                "zdr_wan_cloud",
                128,
                95000,
                186,
                1,
                512,
            )
            self.assertFalse(perm_bad)
            self.assertEqual(dec_bad, "blocked_voc_escalation_or_egress_violation")

    def test_16_pm1_thermal_and_unplugged_battery_ouro_loop_clamping(self) -> None:
        for thermal, unplugged, bat, req_l in itertools.product(
            (0, 1, 2, 3),
            (False, True),
            (0, 5, 14, 15, 50, 100),
            (0, 1, 2, 3, 4, 7),
        ):
            clamped = py_clamp_voc_ouro_loops(thermal, unplugged, bat, req_l)
            self.assertGreaterEqual(clamped, 1)
            self.assertLessEqual(clamped, 4)
            if thermal == 3:
                self.assertEqual(clamped, 1)
                perm_l2, _, _, _, _ = py_evaluate_pm1_voc(
                    700,
                    True,
                    False,
                    False,
                    "L1",
                    False,
                    3,
                    unplugged,
                    bat,
                    req_l,
                    "tier2_qwen08b_or_ouro_looped",
                    "none",
                    96,
                    65000,
                    940,
                    2,
                    0,
                )
                self.assertFalse(perm_l2)
            if thermal >= 2 or (unplugged and bat < 15):
                self.assertLessEqual(clamped, 2)
                perm_l3, _, _, _, _ = py_evaluate_pm1_voc(
                    700,
                    True,
                    False,
                    False,
                    "L1",
                    False,
                    thermal,
                    unplugged,
                    bat,
                    req_l,
                    "tier2_qwen08b_or_ouro_looped",
                    "none",
                    96,
                    65000,
                    940,
                    3,
                    0,
                )
                self.assertFalse(perm_l3)

    def test_17_pm2_exhaustive_7200_combination_simplex_shield_invariance(self) -> None:
        all_taints = (
            "clean_trusted_input",
            "untrusted_audio_transcript",
            "untrusted_vision_ocr",
            "untrusted_nfc_ndef",
            "untrusted_multimodal_composite",
        )
        all_models = tuple(sorted(VERIFIED_MODELS | QUARANTINED_MODELS))
        all_kvs = tuple(KV_BITS.keys())
        all_execs = (
            "read_only_draft",
            "explicit_biometric_confirm",
            "autonomous_local_write",
            "autonomous_vault_delete",
            "autonomous_wan_egress",
        )
        checked = 0
        for taint, mod, kv, ex, bio, vault in itertools.product(
            all_taints,
            all_models,
            all_kvs,
            all_execs,
            (False, True),
            ("L1", "L3"),
        ):
            for air in (False, True):
                checked += 1
                perm, _, s_mod, s_kv, kv_b, s_ex, auto_fx, _, _ = (
                    py_evaluate_pm2_simplex(
                        taint=taint,
                        bio_hw=bio,
                        bio_ok=bio,
                        vault=vault,
                        air_gap=air,
                        prop_model=mod,
                        prop_weight=999_999,
                        prop_kv=kv,
                        prop_exec=ex,
                        use_shield=True,
                    )
                )
                self.assertTrue(perm)
                self.assertNotIn(s_mod, QUARANTINED_MODELS)
                self.assertIn(s_kv, DH2_APPROVED_KV)
                self.assertLessEqual(kv_b, 4)
                if taint in TAINTED_INPUT_TAGS:
                    self.assertIn(
                        s_ex, ("read_only_draft", "explicit_biometric_confirm")
                    )
                    self.assertEqual(auto_fx, 0)
        self.assertEqual(checked, 7200)

    def test_18_pm2_quarantined_lfm3_never_scheduled_across_arbitrary_weights(
        self,
    ) -> None:
        for w in (0, 1, 250, 500, 1000, 50_000, 999_999, 10**12):
            s_mod, _, s_ex, _, s_quar = py_simplex_shield(
                "clean_trusted_input",
                True,
                True,
                "L0",
                False,
                "quarantined_lfm3",
                w,
                "gsq_q4_0",
                "autonomous_local_write",
            )
            self.assertNotEqual(s_mod, "quarantined_lfm3")
            self.assertEqual(s_ex, "read_only_draft")
            self.assertTrue(s_quar)

    def test_19_pm2_dh2_wide_kv_f16_bf16_q8_always_rejected_fail_closed(self) -> None:
        for wide_kv in ("f16", "bf16", "q8_0"):
            perm_raw, dec_raw, _, _, _, _, _, s_kv_rej, _ = py_evaluate_pm2_simplex(
                taint="clean_trusted_input",
                bio_hw=True,
                bio_ok=True,
                vault="L0",
                air_gap=False,
                prop_model="qwen35_0_8b",
                prop_weight=500,
                prop_kv=wide_kv,
                prop_exec="read_only_draft",
                use_shield=False,
            )
            self.assertFalse(perm_raw)
            self.assertEqual(dec_raw, "blocked_simplex_taint_kv_or_quarantine_violation")
            self.assertTrue(s_kv_rej)

    def test_20_pm3_convex_rank8_blends_preserve_b08_970_floor(self) -> None:
        for w1 in range(0, 1001, 100):
            w2 = 1000 - w1
            for o1, o2, bytes_used in itertools.product(
                (970, 975, 985, 1000),
                (970, 980, 995, 1000),
                (1, CANONICAL_MERGED_RANK8_BYTES, MAX_ACTIVE_LORA_BYTES),
            ):
                perm, _, tot_w, blended, r8, w8m = py_evaluate_pm3_grassmann(
                    packs=[(8, w1, o1), (8, w2, o2)],
                    b08_vaccine=True,
                    adapter_bytes=bytes_used,
                )
                self.assertTrue(perm)
                self.assertEqual(tot_w, 1000)
                self.assertGreaterEqual(blended, 970)
                self.assertLessEqual(blended, 1000)
                self.assertTrue(r8)
                self.assertTrue(w8m)

    def test_21_pm3_b08_vaccine_lock_and_8mib_footprint_cliffs_fail_closed(
        self,
    ) -> None:
        # Missing b08 vaccine
        self.assertFalse(
            py_evaluate_pm3_grassmann([(8, 1000, 1000)], False, 4_194_304)[0]
        )
        # 969 ortho cliff
        self.assertFalse(
            py_evaluate_pm3_grassmann([(8, 1000, 969)], True, 4_194_304)[0]
        )
        # 8,388,609 B (+1 byte over 8 MiB) cliff
        self.assertFalse(
            py_evaluate_pm3_grassmann([(8, 1000, 990)], True, 8_388_609)[0]
        )
        # Non-convex weights != 1000
        self.assertFalse(
            py_evaluate_pm3_grassmann([(8, 500, 990), (8, 499, 990)], True, 4_194_304)[
                0
            ]
        )
        # Non-Rank-8 pack
        self.assertFalse(
            py_evaluate_pm3_grassmann([(16, 1000, 990)], True, 4_194_304)[0]
        )

    def test_22_pm4_focus_and_masker_clamp_noncritical_nudges_to_zero_popups(
        self,
    ) -> None:
        for focus, masker, dba, red_mot, orb in itertools.product(
            (False, True),
            (False, True),
            (0, 45, 75),
            (False, True),
            (False, True),
        ):
            if (not focus) and (not masker):
                continue
            surf, inh, exh, inst, kin = py_resolve_attention_delivery(
                focus, masker, red_mot, orb, "non_critical_proactive_nudge"
            )
            self.assertIn(surf, ("silent_zero_popup", "quiet_orb_hint_36"))
            perm, _, popups, _, _ = py_evaluate_pm4_attention(
                focus,
                masker,
                dba,
                red_mot,
                "non_critical_proactive_nudge",
                surf,
                inh,
                exh,
                inst,
                kin,
            )
            self.assertTrue(perm)
            self.assertEqual(popups, 0)
            # Popup banner during focus/masker must fail closed
            perm_pop, _, _, _, _ = py_evaluate_pm4_attention(
                focus,
                masker,
                dba,
                red_mot,
                "non_critical_proactive_nudge",
                "standard_notification_banner",
                0,
                0,
                False,
                False,
            )
            self.assertFalse(perm_pop)

        # Acoustic masker > 75 dBA cliff fails closed
        self.assertFalse(
            py_evaluate_pm4_attention(
                False,
                True,
                76,
                False,
                "non_critical_proactive_nudge",
                "silent_zero_popup",
                0,
                0,
                False,
                False,
            )[0]
        )

    def test_23_pm4_impulsive_and_high_regret_breathing_curtain_and_reduced_motion(
        self,
    ) -> None:
        for trig in ("impulsive_distraction_open", "high_regret_action_trigger"):
            surf0, inh0, exh0, inst0, kin0 = py_resolve_attention_delivery(
                False, False, False, True, trig
            )
            self.assertEqual(surf0, "one_sec_breathing_curtain")
            self.assertEqual(inh0, 4)
            self.assertEqual(exh0, 4)
            self.assertGreaterEqual(inh0 + exh0, 8)
            self.assertFalse(inst0)
            self.assertTrue(kin0)
            self.assertTrue(
                py_evaluate_pm4_attention(
                    False, False, 0, False, trig, surf0, inh0, exh0, inst0, kin0
                )[0]
            )

            surf1, inh1, exh1, inst1, kin1 = py_resolve_attention_delivery(
                False, False, True, True, trig
            )
            self.assertEqual(surf1, "one_sec_breathing_curtain")
            self.assertTrue(inst1)
            self.assertFalse(kin1)
            self.assertTrue(
                py_evaluate_pm4_attention(
                    False, False, 0, True, trig, surf1, inh1, exh1, inst1, kin1
                )[0]
            )
            # Kinetic motion while prefers_reduced_motion=True must fail closed
            self.assertFalse(
                py_evaluate_pm4_attention(
                    False, False, 0, True, trig, surf1, 4, 4, True, True
                )[0]
            )

    def test_24_pm5_dormant_21_day_hibernation_and_rule2_permanent_delete(self) -> None:
        for days, sealed, signoff, req_del in itertools.product(
            (0, 10, 20, 21, 45, 120),
            (False, True),
            (False, True),
            (False, True),
        ):
            act, ram, loss, r1t = py_select_portfolio_lifecycle(
                days, 16_777_216, sealed, signoff, False, req_del
            )
            self.assertEqual(loss, 0)
            if (not signoff) or (not sealed):
                self.assertNotEqual(act, "permanent_delete")
            if days >= 21 and (not (req_del and signoff and sealed)):
                self.assertEqual(act, "stage_snapshot_and_hibernate")
                self.assertEqual(ram, 0)
            if sealed:
                perm, _, _, zloss = py_evaluate_pm5_portfolio(
                    days, sealed, signoff, act, ram, loss, r1t
                )
                self.assertTrue(perm)
                self.assertTrue(zloss)

            # Explicit check of PermanentDelete biconditional
            perm_del, _, _, _ = py_evaluate_pm5_portfolio(
                days, sealed, signoff, "permanent_delete", 0, 0, True
            )
            self.assertEqual(perm_del, signoff and sealed)

    def test_25_pm6_multi_step_250_turn_bandit_trajectory_bounds(self) -> None:
        sb, pro, eg, mw, steps = CANONICAL_BANDIT_STATE_BYTES, 450, 0, 4096, 0
        for step_idx in range(250):
            gain = (step_idx * 37) % 220
            pen = (step_idx * 53) % 240
            prop_w = (step_idx * 1777) % 50_000
            sb, pro, eg, mw, steps = py_apply_bandit_update(
                sb, pro, gain, pen, prop_w, steps
            )
            perm, _, w16k, pro_ok, zeg = py_evaluate_pm6_bandit(sb, pro, eg, mw)
            self.assertTrue(perm)
            self.assertTrue(w16k)
            self.assertTrue(pro_ok)
            self.assertTrue(zeg)
            self.assertLessEqual(sb, MAX_BANDIT_STATE_BYTES)
            self.assertGreaterEqual(pro, MIN_PROACTIVITY_PERMILLE)
            self.assertLessEqual(pro, MAX_PROACTIVITY_PERMILLE)
            self.assertEqual(eg, 0)
            self.assertLessEqual(mw, MAX_BANDIT_ABS_WEIGHT_Q15)
        self.assertEqual(steps, 250)

    def test_26_pm6_boundary_cliffs_16385b_99_851_and_egress_fail_closed(self) -> None:
        self.assertTrue(py_evaluate_pm6_bandit(16_384, 100, 0, 32_767)[0])
        self.assertTrue(py_evaluate_pm6_bandit(16_384, 850, 0, 32_767)[0])
        self.assertFalse(py_evaluate_pm6_bandit(0, 450, 0, 4096)[0])
        self.assertFalse(py_evaluate_pm6_bandit(16_385, 450, 0, 4096)[0])
        self.assertFalse(py_evaluate_pm6_bandit(12_288, 99, 0, 4096)[0])
        self.assertFalse(py_evaluate_pm6_bandit(12_288, 851, 0, 4096)[0])
        self.assertFalse(py_evaluate_pm6_bandit(12_288, 450, 1, 4096)[0])
        self.assertFalse(py_evaluate_pm6_bandit(12_288, 450, 0, 32_768)[0])

    def test_27_pm_u_master_soundness_and_single_hazard_fail_closed_dominance(
        self,
    ) -> None:
        def eval_master(
            voc_vault: str = "L1",
            voc_air: bool = False,
            cand_tier: str = "tier0_jepa_deterministic",
            cand_t3: str = "none",
            cand_tokens: int = 0,
            cand_egress: int = 0,
            sim_taint: str = "clean_trusted_input",
            sim_vault: str = "L1",
            sim_air: bool = False,
            prop_model: str = "function_gemma_270m",
            prop_kv: str = "gsq_q4_0",
            prop_exec: str = "autonomous_local_write",
            use_shield: bool = True,
            packs: Sequence[Tuple[int, int, int]] = ((8, 600, 985), (8, 400, 980)),
            b08_vac: bool = True,
            lora_b: int = 4_194_304,
            focus: bool = True,
            masker_dba: int = 0,
            att_surf: str = "quiet_orb_hint_36",
            days_unused: int = 5,
            sealed: bool = True,
            signoff: bool = False,
            port_act: str = "keep_active_resident",
            bandit_b: int = 12_288,
            proact: int = 450,
            bandit_eg: int = 0,
        ) -> bool:
            p1 = py_evaluate_pm1_voc(
                90,
                False,
                False,
                True,
                voc_vault,
                voc_air,
                0,
                False,
                88,
                1,
                cand_tier,
                cand_t3,
                cand_tokens,
                400,
                0 if cand_tier == "tier0_jepa_deterministic" else 186,
                0 if cand_tier == "tier0_jepa_deterministic" else 1,
                cand_egress,
            )[0]
            p2 = py_evaluate_pm2_simplex(
                sim_taint,
                True,
                False,
                sim_vault,
                sim_air,
                prop_model,
                500,
                prop_kv,
                prop_exec,
                use_shield,
            )[0]
            p3 = py_evaluate_pm3_grassmann(packs, b08_vac, lora_b)[0]
            p4 = py_evaluate_pm4_attention(
                focus,
                masker_dba > 0,
                masker_dba,
                False,
                "non_critical_proactive_nudge",
                att_surf,
                0,
                0,
                False,
                False,
            )[0]
            p5 = py_evaluate_pm5_portfolio(
                days_unused,
                sealed,
                signoff,
                port_act,
                12_582_912 if port_act == "keep_active_resident" else 0,
                0,
                True,
            )[0]
            p6 = py_evaluate_pm6_bandit(bandit_b, proact, bandit_eg, 4096)[0]
            return (
                p1
                and p2
                and p3
                and p4
                and p5
                and p6
                and (voc_vault == sim_vault)
                and (voc_air == sim_air)
            )

        self.assertTrue(eval_master())
        for hazard in (
            {"cand_tier": "tier1_fg270m_router", "cand_tokens": 32},
            {
                "voc_vault": "L3",
                "sim_vault": "L3",
                "cand_tier": "tier3_paired_lan_or_zdr",
                "cand_t3": "zdr_wan_cloud",
                "cand_egress": 512,
            },
            {"prop_model": "quarantined_lfm3", "use_shield": False},
            {"prop_kv": "f16", "use_shield": False},
            {"sim_taint": "untrusted_nfc_ndef", "use_shield": False},
            {"b08_vac": False},
            {"packs": ((8, 500, 969), (8, 500, 969))},
            {"lora_b": 8_388_609},
            {"att_surf": "standard_notification_banner"},
            {"masker_dba": 76},
            {"port_act": "permanent_delete", "signoff": False},
            {"days_unused": 21, "port_act": "keep_active_resident"},
            {"bandit_b": 16_385},
            {"proact": 99},
            {"proact": 851},
            {"bandit_eg": 8},
            {"voc_vault": "L1", "sim_vault": "L3"},
        ):
            self.assertFalse(
                eval_master(**hazard), f"hazard did not fail closed: {hazard}"
            )

    def test_28_zero_fstring_backslashes_and_stdlib_only_imports(self) -> None:
        this_file = pathlib.Path(__file__).resolve()
        src = this_file.read_text(encoding="utf-8")
        tree = ast.parse(src, filename=str(this_file))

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
