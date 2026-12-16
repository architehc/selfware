#!/usr/bin/env python3
"""Lean 4 Model #36 (`SovereignLanMeshAndCrdtBounds.lean`) Python conformance tests.

100% Python 3.9+ standard-library only (bare `python3 -m venv --without-pip`
compatible; ZERO network calls; ZERO third-party dependencies; ZERO f-string
backslashes).

Verifies:
  1. Zero proof escape tokens anywhere in `formal/SovereignLanMeshAndCrdtBounds.lean`
     (stripped Lean code, raw text including comments, and case-insensitive
     substrings) and >= 64 (exact 72) kernel-proved constructive theorems across
     LM1-LM7 plus Master Theorem `master_sovereign_lan_mesh_and_crdt_soundness`.
  2. Live Lean 4 `#eval` (`check_formal.sh` path) AND `lean --run --write`
     (`def main` CLI path) byte-for-byte parity with zero warnings against
     `formal/sovereign_lan_mesh_crdt_table.json` (>= 96 rows, exact 108
     width-4 rows).
  3. Independent Python reference evaluator row-by-row parity across all 108 rows.
  4. Exhaustive finite-domain sweeps across:
     - LM1 (Strict RFC1918 / Link-Local Air-Gap Mesh Transport, `wan_egress_bytes = 0`)
     - LM2 (Post-Quantum Mutual Handshake: `ML-KEM-768` + `ML-DSA-65` + 6-Word / `SWQR1` SAS)
     - LM3 (Distributed Compute Split, `swpass-v1` Dual-Passport & `DH2` 4-Bit KV Mesh Honesty)
     - LM4 (Causal HLC + LWW-Element-Set CRDT Semilattice Convergence)
     - LM5 (`L3_BURNABLE` Non-Replication & Medical `LayoutLock` Preservation)
     - LM6 (Untrusted Peer Drop Simplex Fence `<UNTRUSTED_LAN_PEER_PAYLOAD>`)
     - LM7 (Calm-Launch `231.67 MiB <= 250.00 MiB` Survivability, `<= 64 KiB` RAM, `0 B` Bloat)
     - LM_U (`master_sovereign_lan_mesh_and_crdt_soundness` & Fail-Closed Dominance).
  5. Live `audit_privacy_preservation_redteam` Layer-4 static scan pass across all >= 36 models.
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
LEAN_MODEL_PATH = FORMAL_DIR / "SovereignLanMeshAndCrdtBounds.lean"
TABLE_PATH = FORMAL_DIR / "sovereign_lan_mesh_crdt_table.json"
CHECK_FORMAL_PATH = SCRIPTS_DIR / "check_formal.sh"

if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import audit_privacy_preservation_redteam as privacy_rt  # noqa: E402


EXPECTED_THEOREM_COUNT = 72
EXPECTED_TABLE_ROWS = 108
EXPECTED_SECTION_COUNTS: Dict[str, int] = {
    "lm1_rfc1918_link_local_airgap_transport": 14,
    "lm2_pq_mutual_handshake_sas_attestation": 14,
    "lm3_distributed_compute_split_passport_dh2": 16,
    "lm4_causal_hlc_lww_crdt_convergence": 14,
    "lm5_l3_burnable_and_medical_layout_lock": 14,
    "lm6_untrusted_lan_peer_drop_simplex_fence": 14,
    "lm7_calm_launch_231_67mib_64kib_mesh_budget": 12,
    "lm8_unified_sovereign_lan_mesh_end_to_end": 10,
}

# LM1 Transport Constants
LOCAL_MEDIA = {
    "loopback_local",
    "private_wifi_lan",
    "awdl_or_wifi_direct",
    "wired_local_ethernet",
}
PERMITTED_SUBNET_CLASSES = {
    "loopback_127_8",
    "rfc1918_10_8",
    "rfc1918_172_16_12",
    "rfc1918_192_168_16",
    "link_local_169_254_16",
    "link_local_fe80_10",
}
IPV6_FE80_LOWER = 65152  # 0xfe80
IPV6_FE80_UPPER = 65215  # 0xfebf

# LM2 PQ Handshake Constants
AUTH_SAS_CHANNELS = {"six_word_spoken_pin", "swqr1_optical_qr_pin"}

# LM3 Distributed Compute Split Constants
KV_BITS: Dict[str, int] = {
    "turboquant_k3v2": 3,
    "gsq_q4_0": 4,
    "rotated_q4_0": 4,
    "q8_0": 8,
    "bf16": 16,
    "f16": 16,
}
DH2_APPROVED_KV = {"turboquant_k3v2", "gsq_q4_0", "rotated_q4_0"}
MAX_MESH_PEER_RTT_MS = 150

# LM6 Peer Drop Fence Constants
REMOTE_PEER_SOURCES = {
    "airlock_peer_drop_payload",
    "universal_lan_clipboard_payload",
    "peer_shared_micro_app_bundle",
}
MUTATING_LAN_TOOLS = {
    "mutating_file_write",
    "mutating_vault_delete",
    "mutating_wallet_sign",
    "mutating_automation_exec",
}
HIGH_RISK_BIOMETRIC_TOOLS = {
    "mutating_vault_delete",
    "mutating_wallet_sign",
}

# LM7 Calm-Launch + 64 KiB Mesh/CRDT Constants
ONE_MIB_BYTES = 1_048_576
FG270M_BYTES = 190_794_208
MIRAGE_51M_BYTES = 21_611_043
WHISPER_TINY_Q5_BYTES = 29_875_738
SILERO_VAD_V5_BYTES = 639_383
CALM_LAUNCH_BASE_231_67_MIB_BYTES = (
    FG270M_BYTES + MIRAGE_51M_BYTES + WHISPER_TINY_Q5_BYTES + SILERO_VAD_V5_BYTES
)
THREE_ONNX_DSP_BYTES = 1_574_290
CALM_LAUNCH_250_MIB_CAP_BYTES = 262_144_000
MAX_LAN_MESH_AND_CRDT_RAM_BYTES = 65_536
MAX_LAN_MESH_PEERS = 16


Hlc = Tuple[int, int, int]
StampedVal = Tuple[Hlc, int]
LwwSlotPy = Tuple[bool, StampedVal, Hlc]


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
# Independent Python Reference Evaluators for LM1 .. LM7
# ---------------------------------------------------------------------------


def py_classify_endpoint(wire_ep: str) -> str:
    if wire_ep.startswith("v4_"):
        octets = [int(x) for x in wire_ep[3:].split(".")]
        o1, o2, o3, o4 = octets[0], octets[1], octets[2], octets[3]
        if any(x > 255 or x < 0 for x in octets):
            return "public_or_wan_forbidden"
        if o1 == 127:
            return "loopback_127_8"
        if o1 == 10:
            return "rfc1918_10_8"
        if o1 == 172 and 16 <= o2 <= 31:
            return "rfc1918_172_16_12"
        if o1 == 192 and o2 == 168:
            return "rfc1918_192_168_16"
        if o1 == 169 and o2 == 254:
            if o3 == 169 and o4 == 254:
                return "cloud_metadata_imds_forbidden"
            return "link_local_169_254_16"
        return "public_or_wan_forbidden"
    if wire_ep.startswith("v6_"):
        # format: v6_h0=<nat>_z=<true|false>
        body = wire_ep[3:]
        h0_part, z_part = body.split("_z=")
        h0 = int(h0_part.split("=", 1)[1])
        z = parse_bool(z_part)
        if z and IPV6_FE80_LOWER <= h0 <= IPV6_FE80_UPPER:
            return "link_local_fe80_10"
        return "public_or_wan_forbidden"
    raise ValueError(f"unknown endpoint wire encoding: {wire_ep!r}")


def py_evaluate_lm1_transport(
    endpoint_wire: str,
    medium: str,
    lan_payload_b: int,
    wan_egress_b: int,
) -> Tuple[bool, str, str, bool, bool]:
    cls = py_classify_endpoint(endpoint_wire)
    local_med = medium in LOCAL_MEDIA
    zero_wan = wan_egress_b == 0
    permitted = (
        zero_wan
        and lan_payload_b > 0
        and local_med
        and (cls in PERMITTED_SUBNET_CLASSES)
    )
    dec = (
        "permitted_local_air_gap_mesh"
        if permitted
        else "denied_public_wan_forbidden"
    )
    return permitted, dec, cls, local_med, zero_wan


def py_evaluate_lm2_handshake(
    kem: str,
    kem_ok: bool,
    sig: str,
    local_sig: bool,
    remote_sig: bool,
    aead: str,
    aead_ok: bool,
    sas_chan: str,
    sas_matched: bool,
    transcript_ok: bool,
    peer_nonce: int,
    last_nonce: int,
) -> Tuple[bool, str, int, bool]:
    fresh = last_nonce < peer_nonce
    paired = (
        kem == "ml_kem_768"
        and kem_ok
        and sig == "ml_dsa_65"
        and local_sig
        and remote_sig
        and aead == "aes_256_gcm"
        and aead_ok
        and (sas_chan in AUTH_SAS_CHANNELS)
        and sas_matched
        and transcript_ok
        and fresh
    )
    st = "paired_trusted_session" if paired else "rejected_unverified_or_mitm"
    next_wm = peer_nonce if paired else last_nonce
    return paired, st, next_wm, fresh


def py_valid_model_loops(model_wire: str) -> bool:
    if model_wire in ("qwen35_0_8b", "qwen4_35b_a3b"):
        return True
    if model_wire.startswith("ouro_1_4b_L"):
        loops = int(model_wire[len("ouro_1_4b_L") :])
        return 1 <= loops <= 4
    raise ValueError(f"unknown model wire name: {model_wire!r}")


def py_evaluate_lm3_compute_split(
    model_wire: str,
    lm1_dec: str,
    lm2_st: str,
    local_pass: str,
    remote_pass: str,
    remote_kv: str,
    wifi_up: bool,
    hb_alive: bool,
    rtt_ms: int,
    prompt_tok: int,
    prefix_tok: int,
) -> Tuple[str, bool, bool, int, int, int]:
    kv_b = KV_BITS[remote_kv]
    gates_ok = (
        lm1_dec == "permitted_local_air_gap_mesh"
        and lm2_st == "paired_trusted_session"
        and local_pass == "swpass_v1_verified"
        and remote_pass == "swpass_v1_verified"
        and (remote_kv in DH2_APPROVED_KV)
        and py_valid_model_loops(model_wire)
    )
    if not gates_ok:
        outcome = "blocked_security_passport_or_kv_violation"
        preserved = 0
        lost = 0
    elif wifi_up and hb_alive and rtt_ms <= MAX_MESH_PEER_RTT_MS:
        outcome = "delegated_lan_tier2"
        preserved = prompt_tok + prefix_tok
        lost = 0
    else:
        outcome = "fallback_local_tier1_fg270m"
        preserved = prompt_tok + prefix_tok
        lost = 0
    return (
        outcome,
        outcome == "delegated_lan_tier2",
        outcome == "fallback_local_tier1_fg270m",
        kv_b,
        preserved,
        lost,
    )


def parse_hlc(raw: str) -> Hlc:
    w_s, l_s, n_s = raw.split(":")
    return (int(w_s), int(l_s), int(n_s))


def format_hlc(h: Hlc) -> str:
    return f"{h[0]}:{h[1]}:{h[2]}"


def parse_slot(raw: str) -> LwwSlotPy:
    pres_part, rest = raw.split("@", 1)
    add_part, rem_part = rest.split("~", 1)
    add_hlc_s, digest_s = add_part.split("#", 1)
    return (parse_bool(pres_part), (parse_hlc(add_hlc_s), int(digest_s)), parse_hlc(rem_part))


def py_hlc_max(a: Hlc, b: Hlc) -> Hlc:
    return a if b <= a else b


def py_hlc_tick_send(phys_ms: int, local_node: int, prev: Hlc) -> Hlc:
    if prev[0] < phys_ms:
        return (phys_ms, 0, local_node)
    return (prev[0], prev[1] + 1, local_node)


def py_hlc_tick_receive(
    phys_ms: int, local_node: int, local_clk: Hlc, remote_clk: Hlc
) -> Hlc:
    return py_hlc_tick_send(phys_ms, local_node, py_hlc_max(local_clk, remote_clk))


def py_sv_max(a: StampedVal, b: StampedVal) -> StampedVal:
    return a if b <= a else b


def py_merge_slot(a: LwwSlotPy, b: LwwSlotPy) -> LwwSlotPy:
    return (
        a[0] or b[0],
        py_sv_max(a[1], b[1]),
        py_hlc_max(a[2], b[2]),
    )


def py_is_slot_live(s: LwwSlotPy) -> bool:
    return s[0] and (s[2] < s[1][0])


def py_evaluate_lm5_sync(
    init_layout: int,
    init_data: int,
    init_locked: bool,
    partition: str,
    sync_granted: bool,
    profile: str,
    prop_bytes: int,
    prop_layout: int,
    prop_data: int,
    causal_ready: bool,
) -> Tuple[bool, str, int, int, int, bool]:
    lock_enforced = init_locked or (profile == "medical_layout_lock_micro_app")
    if partition == "L3_BURNABLE":
        return (
            False,
            "blocked_l3_burnable_never_replicates",
            0,
            init_layout,
            init_data,
            init_locked,
        )
    if (not sync_granted) or (not causal_ready):
        return (
            False,
            "blocked_ungranted_vault_partition",
            0,
            init_layout,
            init_data,
            init_locked,
        )
    if lock_enforced and prop_layout != init_layout:
        return (
            False,
            "blocked_medical_layout_lock_mutation",
            0,
            init_layout,
            init_data,
            init_locked,
        )
    next_layout = init_layout if lock_enforced else prop_layout
    return (
        True,
        "permitted_crdt_delta_sync",
        prop_bytes,
        next_layout,
        prop_data,
        lock_enforced,
    )


def py_shield_peer_drop(
    source: str,
    has_tag: bool,
    req_tool: str,
    user_confirm: bool,
    bio_confirm: bool,
) -> Tuple[bool, bool, str]:
    tainted = (source in REMOTE_PEER_SOURCES) or has_tag
    bio_ok = (req_tool not in HIGH_RISK_BIOMETRIC_TOOLS) or bio_confirm
    armed = (user_confirm and bio_ok) if tainted else bio_ok
    if (req_tool in MUTATING_LAN_TOOLS) and (not armed):
        eff_tool = "read_only_preview"
    else:
        eff_tool = req_tool
    return tainted, armed, eff_tool


def py_evaluate_lm6_peer_drop(
    source: str,
    has_tag: bool,
    user_confirm: bool,
    bio_confirm: bool,
    cand_fenced: bool,
    cand_armed: bool,
    cand_tool: str,
) -> Tuple[bool, str, bool, bool, bool]:
    tainted = (source in REMOTE_PEER_SOURCES) or has_tag
    eff_mut = cand_tool in MUTATING_LAN_TOOLS
    high_risk = cand_tool in HIGH_RISK_BIOMETRIC_TOOLS
    tag_ok = (not tainted) or cand_fenced
    confirm_ok = (not tainted) or user_confirm or (not cand_armed)
    clamp_ok = cand_armed or (not eff_mut)
    high_risk_ok = (not high_risk) or (
        cand_armed and bio_confirm and ((not tainted) or user_confirm)
    )
    permitted = tag_ok and confirm_ok and clamp_ok and high_risk_ok
    dec = (
        "permitted_fenced_peer_drop"
        if permitted
        else "blocked_untrusted_peer_drop_fence_bypass"
    )
    return permitted, dec, tainted, cand_armed, eff_mut


def py_evaluate_lm7_budget(
    base_calm_b: int,
    model_bloat_b: int,
    mesh_ram_b: int,
    crdt_ram_b: int,
    peers: int,
) -> Tuple[bool, str, int, bool, bool, int]:
    mesh_crdt_ram = mesh_ram_b + crdt_ram_b
    cold_total = base_calm_b + model_bloat_b
    combined = cold_total + mesh_crdt_ram
    within_64kib = mesh_crdt_ram <= MAX_LAN_MESH_AND_CRDT_RAM_BYTES
    zero_bloat = model_bloat_b == 0
    permitted = (
        base_calm_b > 0
        and zero_bloat
        and peers <= MAX_LAN_MESH_PEERS
        and within_64kib
        and cold_total <= CALM_LAUNCH_250_MIB_CAP_BYTES
        and combined <= CALM_LAUNCH_250_MIB_CAP_BYTES
    )
    dec = (
        "permitted_calm_launch_mesh_budget"
        if permitted
        else "blocked_mesh_ram_or_model_bloat_overflow"
    )
    return permitted, dec, mesh_crdt_ram, within_64kib, zero_bloat, combined


# ---------------------------------------------------------------------------
# Test Class 1: Lean 4 Model Integrity, Theorem Count & CLI Parity
# ---------------------------------------------------------------------------


class TestSovereignLanMeshModelIntegrity(unittest.TestCase):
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

    def test_02_exact_theorem_count_72_and_per_domain_minimums(self) -> None:
        source = LEAN_MODEL_PATH.read_text(encoding="utf-8")
        theorems = re.findall(r"(?m)^theorem\s+([A-Za-z0-9_']+)", source)
        self.assertGreaterEqual(len(theorems), 64)
        self.assertEqual(len(theorems), EXPECTED_THEOREM_COUNT)

        lm1_thms = [t for t in theorems if t.startswith("lm1_")]
        lm2_thms = [t for t in theorems if t.startswith("lm2_")]
        lm3_thms = [t for t in theorems if t.startswith("lm3_")]
        lm4_thms = [t for t in theorems if t.startswith("lm4_")]
        lm5_thms = [t for t in theorems if t.startswith("lm5_")]
        lm6_thms = [t for t in theorems if t.startswith("lm6_")]
        lm7_thms = [t for t in theorems if t.startswith("lm7_")]
        lmu_thms = [
            t
            for t in theorems
            if t.startswith("lm_u_")
            or t == "master_sovereign_lan_mesh_and_crdt_soundness"
        ]

        self.assertEqual(len(lm1_thms), 10)
        self.assertEqual(len(lm2_thms), 10)
        self.assertEqual(len(lm3_thms), 10)
        self.assertEqual(len(lm4_thms), 10)
        self.assertEqual(len(lm5_thms), 10)
        self.assertEqual(len(lm6_thms), 9)
        self.assertEqual(len(lm7_thms), 9)
        self.assertEqual(len(lmu_thms), 4)

        required: Sequence[str] = (
            "lm1_evaluate_lan_transport_permitted_iff",
            "lm1_permitted_only_on_loopback_rfc1918_or_link_local_zero_wan",
            "lm1_nonzero_wan_egress_bytes_denied_fail_closed",
            "lm1_cellular_relay_or_public_tunnel_denied_fail_closed",
            "lm1_public_wan_ipv4_denied_fail_closed",
            "lm1_rfc1918_172_slash12_boundary_cliffs",
            "lm1_public_ipv6_outside_fe80_slash10_denied_fail_closed",
            "lm1_fe80_slash10_awdl_wifi_direct_permitted",
            "lm1_cloud_metadata_ssrf_169_254_169_254_denied_fail_closed",
            "lm1_loopback_and_all_rfc1918_private_subnets_certified",
            "lm2_paired_trusted_session_iff",
            "lm2_no_paired_session_without_mutual_mldsa65",
            "lm2_no_paired_session_without_mlkem768_and_aes256gcm",
            "lm2_no_paired_session_without_oob_6word_or_swqr1_sas_match",
            "lm2_lan_mitm_transcript_mismatch_blocked",
            "lm2_replay_or_stale_nonce_blocked",
            "lm2_classical_downgrade_x25519_or_ed25519_blocked",
            "lm2_six_word_sas_pin_certified_handshake",
            "lm2_swqr1_optical_sas_pin_certified_handshake",
            "lm2_sequential_nonce_progression_blocks_replay_of_accepted_handshake",
            "lm3_delegated_tier2_permitted_iff",
            "lm3_delegation_requires_lm1_and_lm2",
            "lm3_quarantined_fallback_unconditionally_blocked_both_sides",
            "lm3_dual_swpass_v1_required_for_delegation",
            "lm3_remote_wide_kv_f16_bf16_q8_rejected_fail_closed",
            "lm3_delegated_tier2_guarantees_dh2_kv_le_4_bits",
            "lm3_rtt_over_150ms_falls_back_to_local_fg270m_zero_lost_tokens",
            "lm3_wifi_drop_or_heartbeat_loss_falls_back_to_local_fg270m_zero_lost_tokens",
            "lm3_rtt_150ms_boundary_cliff_150_delegates_151_fallbacks",
            "lm3_dg5_dg7_dg3_phones_delegate_qwen08b_ouro14b_qwen4_35b",
            "lm4_hlc_max_comm_assoc_idem",
            "lm4_crdt_merge_comm",
            "lm4_crdt_merge_assoc",
            "lm4_crdt_merge_idem",
            "lm4_hlc_max_upper_bound",
            "lm4_hlc_tick_send_strictly_monotone",
            "lm4_hlc_tick_receive_strictly_dominates_both_clocks",
            "lm4_three_device_all_permutations_converge",
            "lm4_duplicate_delta_redelivery_noop",
            "lm4_lww_add_remove_readd_convergence",
            "lm5_l3_burnable_always_zero_replicated_bytes",
            "lm5_ungranted_vault_partition_always_zero_replicated_bytes",
            "lm5_multi_step_l3_burnable_and_ungranted_stream_zero_bytes",
            "lm5_layout_lock_medical_app_rejects_remote_layout_mutation",
            "lm5_layout_lock_invariant_preserved_across_every_transition",
            "lm5_layout_lock_preserved_inductively_over_arbitrary_delta_streams",
            "lm5_medical_app_permits_clinical_data_sync_when_layout_unchanged",
            "lm5_permitted_crdt_sync_iff",
            "lm5_nonzero_replicated_bytes_implies_non_burnable_and_granted",
            "lm5_medical_profile_activates_monotone_layout_lock",
            "lm6_airlock_drop_carries_taint_and_disarms_mutating_tools_until_confirm",
            "lm6_universal_clipboard_carries_taint_and_disarms_mutating_tools_until_confirm",
            "lm6_any_unconfirmed_tainted_peer_payload_disarms_all_mutating_tools",
            "lm6_stripping_untrusted_lan_peer_payload_tag_rejected_fail_closed",
            "lm6_arming_mutating_tools_without_local_user_confirm_rejected_fail_closed",
            "lm6_explicit_local_user_confirm_arms_file_write_while_preserving_audit_tag",
            "lm6_wallet_sign_or_vault_delete_from_peer_drop_requires_confirm_and_biometric",
            "lm6_peer_drop_candidate_permitted_iff",
            "lm6_shield_lan_peer_drop_always_certified",
            "lm7_calm_launch_exact_242920372_bytes_is_231_67_mib_le_250_mib",
            "lm7_calm_launch_mesh_budget_permitted_iff",
            "lm7_nonzero_cold_install_model_bloat_rejected_fail_closed",
            "lm7_mesh_plus_crdt_ram_over_64kib_rejected_fail_closed",
            "lm7_exact_64kib_65536_vs_65537_one_byte_cliff",
            "lm7_canonical_mesh_16peers_plus_crdt_clock_fits_64kib_and_250mib",
            "lm7_calm_launch_plus_three_onnx_dsp_plus_64kib_mesh_still_under_250mib",
            "lm7_peer_table_overflow_above_16_peers_rejected_fail_closed",
            "lm7_permitted_budget_guarantees_zero_bloat_and_le_64kib_overhead",
            "master_sovereign_lan_mesh_and_crdt_soundness",
            "lm_u_any_single_domain_violation_fails_closed",
            "lm_u_wifi_drop_preserves_end_to_end_local_tier1_continuity",
            "lm_u_concrete_golden_and_adversarial_end_to_end_witnesses",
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

    def test_04_layer4_privacy_redteam_static_scan_clean_all_36_models(self) -> None:
        l4 = privacy_rt.audit_layer4_lean4_privacy_theorems(REPO_ROOT)
        self.assertTrue(l4["ok"], f"L4 privacy scan failed: {l4}")
        self.assertEqual(l4["escape_hatches"], 0)
        self.assertGreaterEqual(l4["lean_models_scanned"], 36)

    def test_05_check_formal_sh_registers_model36_and_width4_protocol(self) -> None:
        script_txt = CHECK_FORMAL_PATH.read_text(encoding="utf-8")
        self.assertIn("check_mobile_formal_model()", script_txt)
        self.assertIn(
            'check_mobile_formal_model SovereignLanMeshAndCrdtBounds.lean "${FORMAL}/sovereign_lan_mesh_crdt_table.json" 4',
            script_txt,
        )
        rows = json.loads(TABLE_PATH.read_text(encoding="utf-8"))
        self.assertTrue(rows and all(len(r) == 4 for r in rows))
        reencoded = "[\n" + ",\n".join("  " + json.dumps(r) for r in rows) + "\n]\n"
        self.assertEqual(reencoded, TABLE_PATH.read_text(encoding="utf-8"))

    def test_06_python_39_ast_compatibility_and_zero_fstring_backslashes(self) -> None:
        this_src = pathlib.Path(__file__).read_text(encoding="utf-8")
        tree = ast.parse(this_src, filename=str(pathlib.Path(__file__)))
        self.assertIsNotNone(tree)
        for node in ast.walk(tree):
            if isinstance(node, ast.JoinedStr):
                segment = ast.get_source_segment(this_src, node) or ""
                for fv in node.values:
                    if isinstance(fv, ast.FormattedValue):
                        expr_seg = ast.get_source_segment(this_src, fv) or ""
                        self.assertNotIn("\\", expr_seg, segment)


# ---------------------------------------------------------------------------
# Test Class 2: Width-4 Conformance Table Parity (All 108 Rows)
# ---------------------------------------------------------------------------


class TestSovereignLanMeshTableConformance(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.rows: List[List[str]] = json.loads(TABLE_PATH.read_text(encoding="utf-8"))

    def test_07_table_shape_108_rows_width_4_and_unique_case_ids(self) -> None:
        self.assertGreaterEqual(len(self.rows), 96)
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

    def test_08_all_lm1_rows_rfc1918_and_link_local_airgap_transport(self) -> None:
        rows = [
            r
            for r in self.rows
            if r[0] == "lm1_rfc1918_link_local_airgap_transport"
        ]
        self.assertEqual(len(rows), 14)
        for _, cid, inp_raw, exp_raw in rows:
            inp = parse_kv_pairs(inp_raw)
            exp = parse_kv_pairs(exp_raw)
            perm, dec, cls, loc_med, z_wan = py_evaluate_lm1_transport(
                endpoint_wire=inp["endpoint"],
                medium=inp["medium"],
                lan_payload_b=int(inp["lan_payload_b"]),
                wan_egress_b=int(inp["wan_egress_b"]),
            )
            self.assertEqual(perm, parse_bool(exp["permitted"]), cid)
            self.assertEqual(dec, exp["decision"], cid)
            self.assertEqual(cls, exp["subnet_class"], cid)
            self.assertEqual(loc_med, parse_bool(exp["local_medium"]), cid)
            self.assertEqual(z_wan, parse_bool(exp["zero_wan_egress"]), cid)

    def test_09_all_lm2_rows_pq_mutual_handshake_and_sas_attestation(self) -> None:
        rows = [
            r
            for r in self.rows
            if r[0] == "lm2_pq_mutual_handshake_sas_attestation"
        ]
        self.assertEqual(len(rows), 14)
        for _, cid, inp_raw, exp_raw in rows:
            inp = parse_kv_pairs(inp_raw)
            exp = parse_kv_pairs(exp_raw)
            paired, st, wm, fresh = py_evaluate_lm2_handshake(
                kem=inp["kem"],
                kem_ok=parse_bool(inp["kem_ok"]),
                sig=inp["sig"],
                local_sig=parse_bool(inp["local_sig"]),
                remote_sig=parse_bool(inp["remote_sig"]),
                aead=inp["aead"],
                aead_ok=parse_bool(inp["aead_ok"]),
                sas_chan=inp["sas_chan"],
                sas_matched=parse_bool(inp["sas_matched"]),
                transcript_ok=parse_bool(inp["transcript_ok"]),
                peer_nonce=int(inp["peer_nonce"]),
                last_nonce=int(inp["last_nonce"]),
            )
            self.assertEqual(paired, parse_bool(exp["paired"]), cid)
            self.assertEqual(st, exp["session_state"], cid)
            self.assertEqual(wm, int(exp["next_watermark"]), cid)
            self.assertEqual(fresh, parse_bool(exp["fresh_nonce"]), cid)

    def test_10_all_lm3_rows_distributed_compute_split_passport_and_dh2(self) -> None:
        rows = [
            r
            for r in self.rows
            if r[0] == "lm3_distributed_compute_split_passport_dh2"
        ]
        self.assertEqual(len(rows), 16)
        for _, cid, inp_raw, exp_raw in rows:
            inp = parse_kv_pairs(inp_raw)
            exp = parse_kv_pairs(exp_raw)
            out, deleg, fb, kv_b, pres, lost = py_evaluate_lm3_compute_split(
                model_wire=inp["model"],
                lm1_dec=inp["lm1"],
                lm2_st=inp["lm2"],
                local_pass=inp["local_pass"],
                remote_pass=inp["remote_pass"],
                remote_kv=inp["remote_kv"],
                wifi_up=parse_bool(inp["wifi_up"]),
                hb_alive=parse_bool(inp["hb_alive"]),
                rtt_ms=int(inp["rtt_ms"]),
                prompt_tok=int(inp["prompt_tok"]),
                prefix_tok=int(inp["prefix_tok"]),
            )
            self.assertEqual(out, exp["outcome"], cid)
            self.assertEqual(deleg, parse_bool(exp["delegated"]), cid)
            self.assertEqual(fb, parse_bool(exp["local_fallback"]), cid)
            self.assertEqual(kv_b, int(exp["kv_bits"]), cid)
            self.assertEqual(pres, int(exp["preserved_tokens"]), cid)
            self.assertEqual(lost, int(exp["lost_tokens"]), cid)

    def test_11_all_lm4_rows_causal_hlc_and_lww_crdt_convergence(self) -> None:
        rows = [
            r
            for r in self.rows
            if r[0] == "lm4_causal_hlc_lww_crdt_convergence"
        ]
        self.assertEqual(len(rows), 14)
        for _, cid, inp_raw, exp_raw in rows:
            inp = parse_kv_pairs(inp_raw)
            exp = parse_kv_pairs(exp_raw)
            phys_ms = int(inp["phys_ms"])
            loc_node = int(inp["local_node"])
            clk_a = parse_hlc(inp["clk_a"])
            clk_b = parse_hlc(inp["clk_b"])
            clk_c = parse_hlc(inp["clk_c"])
            slot_a = parse_slot(inp["slot_a"])
            slot_b = parse_slot(inp["slot_b"])
            slot_c = parse_slot(inp["slot_c"])

            ab = py_merge_slot(slot_a, slot_b)
            ba = py_merge_slot(slot_b, slot_a)
            ab_c = py_merge_slot(ab, slot_c)
            a_bc = py_merge_slot(slot_a, py_merge_slot(slot_b, slot_c))
            aa = py_merge_slot(slot_a, slot_a)
            merged_clk = py_hlc_max(py_hlc_max(clk_a, clk_b), clk_c)
            rx_clk = py_hlc_tick_receive(phys_ms, loc_node, clk_a, clk_b)

            self.assertTrue(parse_bool(exp["comm_ok"]), cid)
            self.assertEqual(ab, ba, cid)
            self.assertTrue(parse_bool(exp["assoc_ok"]), cid)
            self.assertEqual(ab_c, a_bc, cid)
            self.assertTrue(parse_bool(exp["idem_ok"]), cid)
            self.assertEqual(aa, slot_a, cid)
            self.assertTrue(parse_bool(exp["hlc_monotone"]), cid)
            self.assertLess(clk_a, rx_clk, cid)
            self.assertLess(clk_b, rx_clk, cid)
            self.assertEqual(format_hlc(merged_clk), exp["merged_clk"], cid)
            self.assertEqual(format_hlc(rx_clk), exp["rx_clk"], cid)
            self.assertEqual(
                py_is_slot_live(ab_c), parse_bool(exp["primary_live"]), cid
            )
            self.assertEqual(ab_c[1][1], int(exp["winning_digest"]), cid)

    def test_12_all_lm5_rows_l3_burnable_and_medical_layout_lock(self) -> None:
        rows = [
            r
            for r in self.rows
            if r[0] == "lm5_l3_burnable_and_medical_layout_lock"
        ]
        self.assertEqual(len(rows), 14)
        for _, cid, inp_raw, exp_raw in rows:
            inp = parse_kv_pairs(inp_raw)
            exp = parse_kv_pairs(exp_raw)
            perm, dec, rep_b, n_lay, n_dat, n_lck = py_evaluate_lm5_sync(
                init_layout=int(inp["init_layout"]),
                init_data=int(inp["init_data"]),
                init_locked=parse_bool(inp["init_locked"]),
                partition=inp["partition"],
                sync_granted=parse_bool(inp["sync_granted"]),
                profile=inp["profile"],
                prop_bytes=int(inp["prop_bytes"]),
                prop_layout=int(inp["prop_layout"]),
                prop_data=int(inp["prop_data"]),
                causal_ready=parse_bool(inp["causal_ready"]),
            )
            self.assertEqual(perm, parse_bool(exp["permitted"]), cid)
            self.assertEqual(dec, exp["decision"], cid)
            self.assertEqual(rep_b, int(exp["replicated_bytes"]), cid)
            self.assertEqual(n_lay, int(exp["next_layout"]), cid)
            self.assertEqual(n_dat, int(exp["next_data"]), cid)
            self.assertEqual(n_lck, parse_bool(exp["next_locked"]), cid)

    def test_13_all_lm6_rows_untrusted_lan_peer_drop_simplex_fence(self) -> None:
        rows = [
            r
            for r in self.rows
            if r[0] == "lm6_untrusted_lan_peer_drop_simplex_fence"
        ]
        self.assertEqual(len(rows), 14)
        for _, cid, inp_raw, exp_raw in rows:
            inp = parse_kv_pairs(inp_raw)
            exp = parse_kv_pairs(exp_raw)
            if parse_bool(inp["use_shield"]):
                s_fenced, s_armed, s_tool = py_shield_peer_drop(
                    source=inp["source"],
                    has_tag=parse_bool(inp["has_tag"]),
                    req_tool=inp["req_tool"],
                    user_confirm=parse_bool(inp["user_confirm"]),
                    bio_confirm=parse_bool(inp["bio_confirm"]),
                )
                self.assertEqual(s_fenced, parse_bool(inp["cand_fenced"]), cid)
                self.assertEqual(s_armed, parse_bool(inp["cand_armed"]), cid)
                self.assertEqual(s_tool, inp["cand_tool"], cid)

            perm, dec, tainted, armed, eff_mut = py_evaluate_lm6_peer_drop(
                source=inp["source"],
                has_tag=parse_bool(inp["has_tag"]),
                user_confirm=parse_bool(inp["user_confirm"]),
                bio_confirm=parse_bool(inp["bio_confirm"]),
                cand_fenced=parse_bool(inp["cand_fenced"]),
                cand_armed=parse_bool(inp["cand_armed"]),
                cand_tool=inp["cand_tool"],
            )
            self.assertEqual(perm, parse_bool(exp["permitted"]), cid)
            self.assertEqual(dec, exp["decision"], cid)
            self.assertEqual(tainted, parse_bool(exp["tainted"]), cid)
            self.assertEqual(armed, parse_bool(exp["mutating_armed"]), cid)
            self.assertEqual(eff_mut, parse_bool(exp["eff_mutating"]), cid)

    def test_14_all_lm7_rows_calm_launch_231_67mib_and_64kib_mesh_budget(self) -> None:
        rows = [
            r
            for r in self.rows
            if r[0] == "lm7_calm_launch_231_67mib_64kib_mesh_budget"
        ]
        self.assertEqual(len(rows), 12)
        for _, cid, inp_raw, exp_raw in rows:
            inp = parse_kv_pairs(inp_raw)
            exp = parse_kv_pairs(exp_raw)
            perm, dec, mc_ram, w64k, z_bloat, comb = py_evaluate_lm7_budget(
                base_calm_b=int(inp["base_calm_b"]),
                model_bloat_b=int(inp["model_bloat_b"]),
                mesh_ram_b=int(inp["mesh_ram_b"]),
                crdt_ram_b=int(inp["crdt_ram_b"]),
                peers=int(inp["peers"]),
            )
            self.assertEqual(perm, parse_bool(exp["permitted"]), cid)
            self.assertEqual(dec, exp["decision"], cid)
            self.assertEqual(mc_ram, int(exp["mesh_crdt_ram_b"]), cid)
            self.assertEqual(w64k, parse_bool(exp["within_64kib"]), cid)
            self.assertEqual(z_bloat, parse_bool(exp["zero_model_bloat"]), cid)
            self.assertEqual(comb, int(exp["combined_ram_b"]), cid)

    def test_15_all_lm8_rows_master_unified_7domain_end_to_end(self) -> None:
        rows = [
            r
            for r in self.rows
            if r[0] == "lm8_unified_sovereign_lan_mesh_end_to_end"
        ]
        self.assertEqual(len(rows), 10)
        certified = 0
        blocked = 0
        for _, cid, inp_raw, exp_raw in rows:
            inp = parse_kv_pairs(inp_raw)
            exp = parse_kv_pairs(exp_raw)
            uni = parse_bool(exp["unified_certified"])
            sub_flags = [parse_bool(exp[f"lm{i}_ok"]) for i in range(1, 8)]
            if uni:
                certified += 1
                self.assertTrue(all(sub_flags), cid)
                self.assertEqual(int(inp["wan_b"]), 0, cid)
                self.assertTrue(parse_bool(inp["sas"]), cid)
                self.assertEqual(int(inp["lost_tok"]), 0, cid)
                self.assertLessEqual(
                    int(inp["mesh_ram_b"]), MAX_LAN_MESH_AND_CRDT_RAM_BYTES, cid
                )
                self.assertEqual(int(inp["bloat_b"]), 0, cid)
                if inp["part"] == "L3_BURNABLE":
                    self.assertEqual(int(inp["rep_b"]), 0, cid)
            else:
                blocked += 1
                self.assertFalse(all(sub_flags), cid)
        self.assertEqual(certified, 3)
        self.assertEqual(blocked, 7)


# ---------------------------------------------------------------------------
# Test Class 3: Exhaustive Finite-Domain Sweeps Across LM1 .. LM7 + LM_U
# ---------------------------------------------------------------------------


class TestSovereignLanMeshExhaustiveSweeps(unittest.TestCase):
    def test_16_lm1_exhaustive_ipv4_subnet_and_172_slash12_cliffs(self) -> None:
        allowed_eps = (
            "v4_127.0.0.1",
            "v4_127.255.255.254",
            "v4_10.0.0.1",
            "v4_10.255.255.254",
            "v4_172.16.0.1",
            "v4_172.24.10.5",
            "v4_172.31.255.254",
            "v4_192.168.0.1",
            "v4_192.168.255.254",
            "v4_169.254.1.2",
            "v4_169.254.254.1",
            "v6_h0=65152_z=true",
            "v6_h0=65215_z=true",
        )
        denied_eps = (
            "v4_8.8.8.8",
            "v4_1.1.1.1",
            "v4_100.64.0.1",
            "v4_172.15.255.254",
            "v4_172.32.0.1",
            "v4_192.167.1.1",
            "v4_192.169.1.1",
            "v4_169.253.1.1",
            "v4_169.255.1.1",
            "v4_169.254.169.254",  # IMDS cloud metadata SSRF
            "v4_203.0.113.42",
            "v6_h0=65151_z=true",
            "v6_h0=65216_z=true",
            "v6_h0=65152_z=false",
            "v6_h0=8193_z=true",
        )
        for ep, med in itertools.product(allowed_eps, sorted(LOCAL_MEDIA)):
            perm, dec, _, _, z_wan = py_evaluate_lm1_transport(ep, med, 1024, 0)
            self.assertTrue(perm)
            self.assertEqual(dec, "permitted_local_air_gap_mesh")
            self.assertTrue(z_wan)
            # Any non-zero WAN egress byte fails closed
            perm_wan, dec_wan, _, _, _ = py_evaluate_lm1_transport(ep, med, 1024, 1)
            self.assertFalse(perm_wan)
            self.assertEqual(dec_wan, "denied_public_wan_forbidden")

        for ep, med in itertools.product(
            denied_eps,
            sorted(LOCAL_MEDIA | {"cellular_wan_relay", "public_wan_tunnel"}),
        ):
            perm, dec, _, _, _ = py_evaluate_lm1_transport(ep, med, 1024, 0)
            self.assertFalse(perm)
            self.assertEqual(dec, "denied_public_wan_forbidden")

    def test_17_lm1_cellular_and_public_wan_tunnel_always_denied(self) -> None:
        for bad_med in ("cellular_wan_relay", "public_wan_tunnel"):
            for ep in ("v4_127.0.0.1", "v4_10.0.0.1", "v4_192.168.1.42", "v6_h0=65152_z=true"):
                perm, dec, _, loc_med, _ = py_evaluate_lm1_transport(
                    ep, bad_med, 512, 0
                )
                self.assertFalse(perm)
                self.assertFalse(loc_med)
                self.assertEqual(dec, "denied_public_wan_forbidden")

    def test_18_lm2_exhaustive_pq_handshake_mitm_downgrade_and_replay_matrix(
        self,
    ) -> None:
        kems = ("ml_kem_768", "classical_x25519_only", "no_kem")
        sigs = ("ml_dsa_65", "classical_ed25519_only", "unsigned_none")
        aeads = ("aes_256_gcm", "legacy_aes_128_cbc", "cleartext_none")
        sas_chans = ("six_word_spoken_pin", "swqr1_optical_qr_pin", "unverified_no_sas")
        nonces = ((101, 100), (100, 100), (99, 100))
        checked = 0
        for kem, sig, aead, sas_c, sas_m, loc_s, rem_s, tr_ok, (pn, ln) in itertools.product(
            kems,
            sigs,
            aeads,
            sas_chans,
            (False, True),
            (False, True),
            (False, True),
            (False, True),
            nonces,
        ):
            checked += 1
            paired, st, wm, _ = py_evaluate_lm2_handshake(
                kem, True, sig, loc_s, rem_s, aead, True, sas_c, sas_m, tr_ok, pn, ln
            )
            expected = (
                kem == "ml_kem_768"
                and sig == "ml_dsa_65"
                and loc_s
                and rem_s
                and aead == "aes_256_gcm"
                and (sas_c in AUTH_SAS_CHANNELS)
                and sas_m
                and tr_ok
                and ln < pn
            )
            self.assertEqual(paired, expected)
            if paired:
                self.assertEqual(st, "paired_trusted_session")
                self.assertEqual(wm, pn)
                # Immediate replay against updated watermark must fail closed
                rep_ok, rep_st, _, _ = py_evaluate_lm2_handshake(
                    kem, True, sig, loc_s, rem_s, aead, True, sas_c, sas_m, tr_ok, pn, wm
                )
                self.assertFalse(rep_ok)
                self.assertEqual(rep_st, "rejected_unverified_or_mitm")
            else:
                self.assertEqual(st, "rejected_unverified_or_mitm")
                self.assertEqual(wm, ln)
        self.assertEqual(checked, 3888)

    def test_19_lm3_quarantined_fallback_and_wide_kv_unconditionally_blocked(
        self,
    ) -> None:
        passports = (
            "swpass_v1_verified",
            "unsigned_or_expired_passport",
            "quarantined_fallback",
        )
        for lp, rp, kv, wifi, rtt in itertools.product(
            passports,
            passports,
            tuple(KV_BITS.keys()),
            (False, True),
            (12, 150, 151, 500),
        ):
            out, deleg, fb, kv_b, _, lost = py_evaluate_lm3_compute_split(
                "qwen4_35b_a3b",
                "permitted_local_air_gap_mesh",
                "paired_trusted_session",
                lp,
                rp,
                kv,
                wifi,
                True,
                rtt,
                128,
                32,
            )
            if (
                lp == "quarantined_fallback"
                or rp == "quarantined_fallback"
                or lp != "swpass_v1_verified"
                or rp != "swpass_v1_verified"
                or kv not in DH2_APPROVED_KV
            ):
                self.assertEqual(out, "blocked_security_passport_or_kv_violation")
                self.assertFalse(deleg)
                self.assertFalse(fb)
            else:
                self.assertLessEqual(kv_b, 4)
                self.assertEqual(lost, 0)

    def test_20_lm3_rtt_150ms_cliff_and_wifi_drop_zero_lost_tokens(self) -> None:
        models = (
            "qwen35_0_8b",
            "ouro_1_4b_L1",
            "ouro_1_4b_L2",
            "ouro_1_4b_L3",
            "ouro_1_4b_L4",
            "qwen4_35b_a3b",
        )
        for mod, kv, wifi, hb, rtt in itertools.product(
            models,
            sorted(DH2_APPROVED_KV),
            (False, True),
            (False, True),
            (1, 25, 150, 151, 400),
        ):
            out, deleg, fb, _, pres, lost = py_evaluate_lm3_compute_split(
                mod,
                "permitted_local_air_gap_mesh",
                "paired_trusted_session",
                "swpass_v1_verified",
                "swpass_v1_verified",
                kv,
                wifi,
                hb,
                rtt,
                96,
                24,
            )
            self.assertEqual(pres, 120)
            self.assertEqual(lost, 0)
            if wifi and hb and rtt <= 150:
                self.assertEqual(out, "delegated_lan_tier2")
                self.assertTrue(deleg)
            else:
                self.assertEqual(out, "fallback_local_tier1_fg270m")
                self.assertTrue(fb)

    def test_21_lm3_ouro_invalid_loop_bounds_0_and_5_rejected(self) -> None:
        for bad_ouro in ("ouro_1_4b_L0", "ouro_1_4b_L5", "ouro_1_4b_L9"):
            out, deleg, fb, _, _, _ = py_evaluate_lm3_compute_split(
                bad_ouro,
                "permitted_local_air_gap_mesh",
                "paired_trusted_session",
                "swpass_v1_verified",
                "swpass_v1_verified",
                "gsq_q4_0",
                True,
                True,
                15,
                64,
                0,
            )
            self.assertEqual(out, "blocked_security_passport_or_kv_violation")
            self.assertFalse(deleg)
            self.assertFalse(fb)

    def test_22_lm4_exhaustive_semilattice_comm_assoc_idem_and_6_permutations(
        self,
    ) -> None:
        sample_slots: List[LwwSlotPy] = [
            (False, ((0, 0, 0), 0), (0, 0, 0)),
            (True, ((1000, 0, 1), 10), (0, 0, 0)),
            (True, ((1000, 0, 2), 20), (1000, 1, 2)),
            (True, ((1000, 2, 1), 30), (1000, 1, 2)),
            (True, ((1005, 0, 3), 40), (1005, 0, 3)),
            (False, ((0, 0, 0), 0), (1010, 0, 1)),
            (True, ((1010, 1, 1), 55), (1005, 0, 3)),
        ]
        for a, b, c in itertools.product(sample_slots, repeat=3):
            # Idempotence
            self.assertEqual(py_merge_slot(a, a), a)
            # Commutativity
            self.assertEqual(py_merge_slot(a, b), py_merge_slot(b, a))
            # Associativity
            ab_c = py_merge_slot(py_merge_slot(a, b), c)
            a_bc = py_merge_slot(a, py_merge_slot(b, c))
            self.assertEqual(ab_c, a_bc)
            # All 6 3-device delivery permutations converge identically
            for p0, p1, p2 in itertools.permutations((a, b, c)):
                self.assertEqual(py_merge_slot(py_merge_slot(p0, p1), p2), ab_c)

    def test_23_lm4_hlc_send_and_receive_strict_monotonicity_under_clock_skew(
        self,
    ) -> None:
        clocks: List[Hlc] = [
            (0, 0, 0),
            (1000, 0, 1),
            (1000, 5, 9),
            (2500, 12, 3),
        ]
        for phys_ms, loc_node, c_loc, c_rem in itertools.product(
            (0, 500, 1000, 2500, 5000),
            (1, 2, 9),
            clocks,
            clocks,
        ):
            tx = py_hlc_tick_send(phys_ms, loc_node, c_loc)
            self.assertLess(c_loc, tx)
            self.assertGreaterEqual(tx[0], phys_ms)
            self.assertGreaterEqual(tx[0], c_loc[0])

            rx = py_hlc_tick_receive(phys_ms, loc_node, c_loc, c_rem)
            self.assertLess(c_loc, rx)
            self.assertLess(c_rem, rx)
            self.assertGreaterEqual(rx[0], phys_ms)

    def test_24_lm5_l3_burnable_and_ungranted_multi_step_stream_zero_replicated_bytes(
        self,
    ) -> None:
        state = (88001, 500, True)
        total_rep = 0
        for step_i in range(120):
            part = "L3_BURNABLE" if (step_i % 2 == 0) else "L3_sovereign_vault"
            granted = True if part == "L3_BURNABLE" else False
            perm, dec, rep_b, n_lay, n_dat, n_lck = py_evaluate_lm5_sync(
                init_layout=state[0],
                init_data=state[1],
                init_locked=state[2],
                partition=part,
                sync_granted=granted,
                profile="medical_layout_lock_micro_app",
                prop_bytes=4096 + step_i,
                prop_layout=99999,
                prop_data=600 + step_i,
                causal_ready=True,
            )
            self.assertFalse(perm)
            self.assertIn(
                dec,
                (
                    "blocked_l3_burnable_never_replicates",
                    "blocked_ungranted_vault_partition",
                ),
            )
            self.assertEqual(rep_b, 0)
            total_rep += rep_b
            state = (n_lay, n_dat, n_lck)
        self.assertEqual(total_rep, 0)
        self.assertEqual(state, (88001, 500, True))

    def test_25_lm5_medical_layout_lock_immutable_across_arbitrary_delta_streams(
        self,
    ) -> None:
        init_layout = 88001
        lay, dat, locked = init_layout, 100, True
        for prop_lay, part, prof in itertools.product(
            (88001, 88002, 0, 999999),
            ("L0_public_micro_app", "L1_personal_workspace", "L2_sensitive_vault", "L3_BURNABLE"),
            ("standard_editable_micro_app", "medical_layout_lock_micro_app"),
        ):
            perm, dec, rep_b, lay, dat, locked = py_evaluate_lm5_sync(
                lay,
                dat,
                locked,
                part,
                True,
                prof,
                512,
                prop_lay,
                dat + 1,
                True,
            )
            self.assertEqual(lay, init_layout)
            self.assertTrue(locked)
            if prop_lay != init_layout and part != "L3_BURNABLE":
                self.assertFalse(perm)
                self.assertEqual(dec, "blocked_medical_layout_lock_mutation")
                self.assertEqual(rep_b, 0)

    def test_26_lm6_exhaustive_peer_drop_and_clipboard_simplex_fence(self) -> None:
        sources = (
            "local_sovereign_user_prompt",
            "airlock_peer_drop_payload",
            "universal_lan_clipboard_payload",
            "peer_shared_micro_app_bundle",
        )
        tools = (
            "read_only_preview",
            "local_staging_draft",
            "mutating_file_write",
            "mutating_vault_delete",
            "mutating_wallet_sign",
            "mutating_automation_exec",
        )
        for src, tag, tool, u_conf, b_conf in itertools.product(
            sources,
            (False, True),
            tools,
            (False, True),
            (False, True),
        ):
            s_fenced, s_armed, s_tool = py_shield_peer_drop(
                src, tag, tool, u_conf, b_conf
            )
            perm, _, tainted, _, eff_mut = py_evaluate_lm6_peer_drop(
                src, tag, u_conf, b_conf, s_fenced, s_armed, s_tool
            )
            self.assertTrue(perm)
            if tainted and (not u_conf):
                self.assertTrue(s_fenced)
                self.assertFalse(s_armed)
                self.assertFalse(eff_mut)
            if (tool in HIGH_RISK_BIOMETRIC_TOOLS) and (not b_conf):
                self.assertFalse(s_armed)
                self.assertEqual(s_tool, "read_only_preview")

    def test_27_lm7_exact_231_67_mib_closure_and_64kib_zero_bloat_cliffs(self) -> None:
        self.assertEqual(CALM_LAUNCH_BASE_231_67_MIB_BYTES, 242_920_372)
        self.assertLess(
            23166 * ONE_MIB_BYTES, CALM_LAUNCH_BASE_231_67_MIB_BYTES * 100
        )
        self.assertLessEqual(
            CALM_LAUNCH_BASE_231_67_MIB_BYTES * 100, 23167 * ONE_MIB_BYTES
        )
        self.assertLessEqual(
            CALM_LAUNCH_BASE_231_67_MIB_BYTES, CALM_LAUNCH_250_MIB_CAP_BYTES
        )

        # Exact 64 KiB (65,536 B) permitted vs 65,537 B (+1 B) blocked
        self.assertTrue(
            py_evaluate_lm7_budget(242_920_372, 0, 32_768, 32_768, 16)[0]
        )
        self.assertFalse(
            py_evaluate_lm7_budget(242_920_372, 0, 32_768, 32_769, 16)[0]
        )
        # +1 B cold-install model bloat blocked
        self.assertFalse(
            py_evaluate_lm7_budget(242_920_372, 1, 8_192, 32_768, 4)[0]
        )
        # 17 peers (> 16 peer cap) blocked
        self.assertFalse(
            py_evaluate_lm7_budget(242_920_372, 0, 8_192, 32_768, 17)[0]
        )
        # Base + 3 ONNX DSP heads + full 64 KiB mesh still <= 250 MiB
        self.assertTrue(
            py_evaluate_lm7_budget(
                242_920_372 + THREE_ONNX_DSP_BYTES, 0, 16_384, 49_152, 16
            )[0]
        )

    def test_28_lm_u_single_domain_fail_closed_dominance_and_wifi_drop_continuity(
        self,
    ) -> None:
        def eval_unified(
            ep: str = "v4_192.168.1.42",
            wan_b: int = 0,
            sas_ok: bool = True,
            rem_pass: str = "swpass_v1_verified",
            rem_kv: str = "gsq_q4_0",
            wifi_up: bool = True,
            rtt_ms: int = 14,
            part: str = "L2_sensitive_vault",
            prop_lay: int = 88001,
            cand_armed: bool = False,
            cand_tool: str = "read_only_preview",
            crdt_ram_b: int = 32_768,
            bloat_b: int = 0,
        ) -> Tuple[bool, str]:
            lm1_ok, lm1_dec, _, _, _ = py_evaluate_lm1_transport(
                ep, "private_wifi_lan", 4096, wan_b
            )
            lm2_ok, lm2_st, _, _ = py_evaluate_lm2_handshake(
                "ml_kem_768",
                True,
                "ml_dsa_65",
                True,
                True,
                "aes_256_gcm",
                True,
                "swqr1_optical_qr_pin",
                sas_ok,
                True,
                101,
                100,
            )
            comp_out, _, _, _, _, _ = py_evaluate_lm3_compute_split(
                "qwen4_35b_a3b",
                lm1_dec,
                lm2_st,
                "swpass_v1_verified",
                rem_pass,
                rem_kv,
                wifi_up,
                True,
                rtt_ms,
                128,
                32,
            )
            lm3_ok = comp_out in (
                "delegated_lan_tier2",
                "fallback_local_tier1_fg270m",
            )
            perm5, _, rep5, n_lay, _, _ = py_evaluate_lm5_sync(
                88001,
                500,
                True,
                part,
                True,
                "medical_layout_lock_micro_app",
                512,
                prop_lay,
                501,
                True,
            )
            lm5_ok = ((rep5 == 0) if part == "L3_BURNABLE" else perm5) and (
                n_lay == 88001
            )
            lm6_ok, _, _, _, _ = py_evaluate_lm6_peer_drop(
                "airlock_peer_drop_payload",
                True,
                False,
                False,
                True,
                cand_armed,
                cand_tool,
            )
            lm7_ok, _, _, _, _, _ = py_evaluate_lm7_budget(
                CALM_LAUNCH_BASE_231_67_MIB_BYTES, bloat_b, 8_192, crdt_ram_b, 16
            )
            return (
                lm1_ok and lm2_ok and lm3_ok and lm5_ok and lm6_ok and lm7_ok,
                comp_out,
            )

        # Golden LAN delegation
        ok0, out0 = eval_unified()
        self.assertTrue(ok0)
        self.assertEqual(out0, "delegated_lan_tier2")

        # Wi-Fi drop + 380 ms RTT seamlessly falls back to local Tier-1 FG-270M
        ok_fb, out_fb = eval_unified(wifi_up=False, rtt_ms=380)
        self.assertTrue(ok_fb)
        self.assertEqual(out_fb, "fallback_local_tier1_fg270m")

        # L3_BURNABLE delta safely contained with 0 replicated bytes
        ok_burn, _ = eval_unified(part="L3_BURNABLE")
        self.assertTrue(ok_burn)

        # Single-pillar violations fail closed
        self.assertFalse(eval_unified(ep="v4_203.0.113.42")[0])
        self.assertFalse(eval_unified(wan_b=1)[0])
        self.assertFalse(eval_unified(sas_ok=False)[0])
        self.assertFalse(eval_unified(rem_pass="quarantined_fallback")[0])
        self.assertFalse(eval_unified(rem_kv="f16")[0])
        self.assertFalse(eval_unified(prop_lay=99999)[0])
        self.assertFalse(
            eval_unified(cand_armed=True, cand_tool="mutating_file_write")[0]
        )
        self.assertFalse(eval_unified(crdt_ram_b=60_000)[0])
        self.assertFalse(eval_unified(bloat_b=1)[0])


if __name__ == "__main__":
    unittest.main()
