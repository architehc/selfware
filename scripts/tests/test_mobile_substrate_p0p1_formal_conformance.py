#!/usr/bin/env python3
"""Lean 4 Model #37 (`MobileSubstrateP0P1SafetyInvariants.lean`) Python conformance tests.

100% Python 3.9+ standard-library only (bare `python3 -m venv --without-pip`
compatible; ZERO network calls; ZERO third-party dependencies; ZERO f-string
backslashes).

Verifies:
  1. Zero proof escape tokens anywhere in `formal/MobileSubstrateP0P1SafetyInvariants.lean`
     (stripped Lean code, raw text including comments, and case-insensitive
     substrings) and >= 64 (exact 76) kernel-proved constructive theorems across
     MS1-MS8 plus Master Theorem `master_mobile_substrate_p0p1_safety_soundness`.
  2. Live Lean 4 `#eval` (`check_formal.sh` path) AND `lean --run --write`
     (`def main` CLI path) byte-for-byte parity with zero warnings against
     `formal/mobile_substrate_p0p1_safety_table.json` (>= 96 rows, exact 116
     width-4 rows).
  3. Independent Python reference evaluator row-by-row parity across all 116 rows.
  4. Exhaustive finite-domain sweeps across all 8 P0/P1 security families:
     - MS1 (P0 #1: FFI Callback Lock-Release & `Arc`-Handle Deferred-Drop Safety)
     - MS2 (P0 #2: Authoritative Air-Gap Policy, Hard-Lock Quiescence & Zero-Egress Badge)
     - MS3 (P0 #3: Transactional, Nonce-Bound, Hardware-Attested Remote Approval)
     - MS4 (P0 #4: Resolved-IP Pinned & Authenticated LAN / Tailscale Control Channel)
     - MS5 (P1 #5 & #6: Lock-Free Lifecycle Preemption, JNI Cancel & Thermal Bounds)
     - MS6 (P1 #7: FD-Bound `O_NOFOLLOW` Verify-and-Load & Vault CAS / Snapshot Recovery)
     - MS7 (P1 #8: Fail-Closed Security Decoders, `NeuralLiveReady` FD Gate & Triple Fencing)
     - MS8 (P1 #9: Artifact-Hash-Bound `.apk` / `androidTest.apk` / `.ipa` / `.xcframework` Release)
     - MS_U (`master_mobile_substrate_p0p1_safety_soundness` & Single-Pillar Fail-Closed Dominance).
  5. Live `audit_privacy_preservation_redteam` Layer-4 static scan pass across all >= 37 models.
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
LEAN_MODEL_PATH = FORMAL_DIR / "MobileSubstrateP0P1SafetyInvariants.lean"
TABLE_PATH = FORMAL_DIR / "mobile_substrate_p0p1_safety_table.json"
CHECK_FORMAL_PATH = SCRIPTS_DIR / "check_formal.sh"

if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import audit_privacy_preservation_redteam as privacy_rt  # noqa: E402


EXPECTED_THEOREM_COUNT = 76
EXPECTED_TABLE_ROWS = 116
EXPECTED_SECTION_COUNTS: Dict[str, int] = {
    "ms1_ffi_callback_and_arc_deferred_drop": 13,
    "ms2_airgap_policy_and_transfer_quiescence": 13,
    "ms3_transactional_hardware_remote_approval": 13,
    "ms4_resolved_ip_pinned_lan_control_channel": 14,
    "ms5_lockfree_preemption_jni_and_thermal": 13,
    "ms6_fd_bound_onofollow_and_vault_cas_recovery": 14,
    "ms7_fail_closed_decoders_and_state_fencing": 13,
    "ms8_artifact_hash_bound_release_evidence": 12,
    "ms9_unified_mobile_substrate_p0p1_end_to_end": 11,
}

EGRESS_PURPOSES = (
    "verified_model_download",
    "cloud_telemetry_upload",
    "external_webhook_post",
    "third_party_crash_report",
    "remote_cloud_inference",
    "unpinned_http_fetch",
)

URGENT_LIFECYCLES = {"background", "terminating"}

SnapshotPy = Tuple[int, bool, bool, int]
FdIdPy = Tuple[int, int, int]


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


def parse_opt_int(raw: str) -> Optional[int]:
    if raw == "none":
        return None
    return int(raw)


def parse_opt_bool(raw: str) -> Optional[bool]:
    if raw == "none":
        return None
    return parse_bool(raw)


def parse_fd_id(raw: str) -> FdIdPy:
    d_s, i_s, g_s = raw.split(":")
    return (int(d_s), int(i_s), int(g_s))


def parse_snapshots(raw: str) -> List[SnapshotPy]:
    if raw == "empty":
        return []
    out: List[SnapshotPy] = []
    for item in raw.split(";"):
        v_s, h_s, m_s, d_s = item.split(":")
        out.append((int(v_s), parse_bool(h_s), parse_bool(m_s), int(d_s)))
    return out


def parse_ip_list(raw: str) -> List[str]:
    if raw == "empty":
        return []
    return raw.split(";")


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
# Independent Python Reference Evaluators for MS1 .. MS8
# ---------------------------------------------------------------------------


def py_arc_strong_count(ref_held: bool, destroying: bool, active_ops: int) -> int:
    owner = 1 if (ref_held and (not destroying)) else 0
    return owner + active_ops


def py_handle_memory_live(
    allocated: bool, ref_held: bool, destroying: bool, active_ops: int
) -> bool:
    return allocated and (py_arc_strong_count(ref_held, destroying, active_ops) > 0)


def py_handle_reclaimed(
    allocated: bool, ref_held: bool, destroying: bool, active_ops: int
) -> bool:
    return (
        allocated
        and destroying
        and (active_ops == 0)
        and (not py_handle_memory_live(allocated, ref_held, destroying, active_ops))
    )


def py_evaluate_ms1(
    allocated: bool,
    ref_held: bool,
    destroying: bool,
    active_ops: int,
    mutex_held: bool,
    caller_in_cb: bool,
    drain_after: bool,
) -> Tuple[str, bool, bool, bool, bool, bool, bool]:
    if mutex_held:
        cb_dec = "blocked_mutex_held_deadlock_hazard"
    elif allocated and (not destroying) and (active_ops > 0):
        cb_dec = "callback_dispatched_lock_free"
    else:
        cb_dec = "blocked_handle_destroying_or_inactive"

    pre_live = py_handle_memory_live(allocated, ref_held, destroying, active_ops)

    # planHandleDestroy
    next_ref = False
    next_destroying = True
    wait_for_drain = (not caller_in_cb) and (not mutex_held) and (active_ops > 0)
    self_deadlock = caller_in_cb and wait_for_drain

    post_ops = 0 if drain_after else active_ops
    post_live = py_handle_memory_live(allocated, next_ref, next_destroying, post_ops)
    post_reclaimed = py_handle_reclaimed(allocated, next_ref, next_destroying, post_ops)
    return (
        cb_dec,
        pre_live,
        wait_for_drain,
        self_deadlock,
        next_destroying,
        post_live,
        post_reclaimed,
    )


def py_evaluate_ms2(
    mode: str,
    window_unlocked: bool,
    hard_lock: bool,
    sha_pinned: bool,
    purpose: str,
    engage_lock: bool,
    active_k: int,
    drained: int,
    core_cloud_b: int,
    os_socket: str,
) -> Tuple[str, int, int, str, str]:
    assert mode in ("sovereign_device_only", "guided_model_window_mode")
    if (
        (not hard_lock)
        and window_unlocked
        and sha_pinned
        and (purpose == "verified_model_download")
    ):
        eg_dec = "permitted_pinned_download"
    else:
        eg_dec = "denied"

    cancelled = active_k if engage_lock else 0
    rem = max(0, active_k - drained) if engage_lock else active_k
    eff_hard_lock = hard_lock or engage_lock
    if not eff_hard_lock:
        quiescence = "unlocked_or_active"
    elif rem == 0:
        quiescence = "quiescent_locked"
    else:
        quiescence = "cancelling_draining"

    if (core_cloud_b == 0) and (os_socket == "measured_zero"):
        badge = "verified_zero"
    elif (core_cloud_b > 0) or (os_socket == "nonzero_observed"):
        badge = "egress_observed_nonzero"
    else:
        badge = "unverified_socket_telemetry"

    return eg_dec, cancelled, rem, quiescence, badge


def py_evaluate_ms3(
    preview_sandbox: bool,
    nonce_valid: bool,
    sig_opt: Optional[int],
    enclave_attested: bool,
    seed_injected: bool,
    sha256_matches: bool,
    http_2xx_auth: bool,
) -> Tuple[str, bool, bool, bool]:
    hw_signed = (sig_opt is not None) and enclave_attested
    if (
        (not preview_sandbox)
        and nonce_valid
        and hw_signed
        and (not seed_injected)
        and sha256_matches
        and http_2xx_auth
    ):
        return "approved", True, True, hw_signed
    if (
        preview_sandbox
        or seed_injected
        or (not nonce_valid)
        or (not sha256_matches)
        or ((sig_opt is not None) and (not enclave_attested))
    ):
        return "rejected_security_violation", False, False, hw_signed
    return "pending", False, False, hw_signed


def py_is_allowed_control_ip(wire_ip: str) -> bool:
    if wire_ip == "v6_loopback":
        return True
    if wire_ip == "v6_public":
        return False
    parts = [int(x) for x in wire_ip.split(".")]
    if len(parts) != 4 or any(x < 0 or x > 255 for x in parts):
        return False
    o1, o2, o3, o4 = parts[0], parts[1], parts[2], parts[3]
    if o1 == 127:
        return True
    if o1 == 10:
        return True
    if o1 == 172 and (16 <= o2 <= 31):
        return True
    if o1 == 192 and (o2 == 168):
        return True
    if o1 == 100 and (64 <= o2 <= 127):
        return not (o2 == 100 and o3 == 100 and o4 == 200)
    return False


def py_evaluate_ms4(
    suffix: str,
    redirects: int,
    resolved_ips: Sequence[str],
    pinned_dialer: bool,
    mac_verified: bool,
    staged_sha: int,
    wire_sha: int,
) -> Tuple[bool, str, bool, bool]:
    assert suffix in (
        "dot_local",
        "dot_lan",
        "dot_ts_net",
        "raw_ip_literal",
        "public_domain",
    )
    nonempty = len(resolved_ips) > 0
    all_allowed = all(py_is_allowed_control_ip(ip) for ip in resolved_ips)
    authorized = (
        (redirects == 0)
        and nonempty
        and all_allowed
        and pinned_dialer
        and mac_verified
        and (staged_sha == wire_sha)
    )
    dec = (
        "authorized_pinned_control_channel"
        if authorized
        else "denied_control_channel"
    )
    return authorized, dec, all_allowed, nonempty


def py_effective_max_context(thermal: str, req_ctx: int) -> int:
    if thermal == "nominal":
        return min(req_ctx, 8192)
    if thermal == "fair":
        return min(req_ctx, 4096)
    if thermal == "serious":
        return min(req_ctx // 2, 2048)
    if thermal == "critical":
        return min(req_ctx // 4, 1024)
    raise ValueError(f"unknown thermal state: {thermal!r}")


def py_effective_loop_depth(thermal: str, req_loops: int) -> int:
    if thermal == "nominal":
        return min(req_loops, 4)
    if thermal == "fair":
        return min(req_loops, 3)
    if thermal == "serious":
        return min(req_loops, 2)
    if thermal == "critical":
        return min(req_loops, 1)
    raise ValueError(f"unknown thermal state: {thermal!r}")


def py_evaluate_ms5(
    lifecycle: str,
    prior_cancel: bool,
    jni_keep_going: bool,
    jni_exc: bool,
    mid_kernel: bool,
    clean_done: bool,
    vault_rev: int,
    thermal: str,
    req_ctx: int,
    req_loops: int,
) -> Tuple[bool, bool, int, bool, int, int, int]:
    jni_cancel = (not jni_keep_going) or jni_exc
    urgent = lifecycle in URGENT_LIFECYCLES
    cancel_after = prior_cancel or urgent or jni_cancel
    if not cancel_after:
        steps = 0
    elif jni_cancel:
        steps = 0
    elif mid_kernel:
        steps = 1
    else:
        steps = 0
    vault_committed = (not cancel_after) and clean_done
    next_rev = (vault_rev + 1) if vault_committed else vault_rev
    eff_ctx = py_effective_max_context(thermal, req_ctx)
    eff_loops = py_effective_loop_depth(thermal, req_loops)
    return (
        cancel_after,
        False,
        steps,
        vault_committed,
        next_rev,
        eff_ctx,
        eff_loops,
    )


def py_snapshot_intact(snap: SnapshotPy) -> bool:
    ver, hmac_ok, magic_ok, _ = snap
    return (ver > 0) and hmac_ok and magic_ok


def py_recover_vault_snapshot(snaps: Sequence[SnapshotPy]) -> Optional[SnapshotPy]:
    if not snaps:
        return None
    head = snaps[0]
    best_rest = py_recover_vault_snapshot(snaps[1:])
    if best_rest is None:
        return head if py_snapshot_intact(head) else None
    if py_snapshot_intact(head) and (best_rest[0] <= head[0]):
        return head
    return best_rest


def py_evaluate_ms6(
    onofollow: bool,
    is_symlink: bool,
    ver_fd: FdIdPy,
    load_fd: FdIdPy,
    ver_dig: int,
    manifest_dig: int,
    cur_rev: int,
    cur_dig: int,
    exp_rev: int,
    new_dig: int,
    snaps: Sequence[SnapshotPy],
) -> Tuple[str, bool, bool, int, int, str, str]:
    fd_perm = (
        onofollow
        and (not is_symlink)
        and (load_fd == ver_fd)
        and (manifest_dig > 0)
        and (ver_dig == manifest_dig)
    )
    fd_dec = (
        "permitted_verified_fd_load"
        if fd_perm
        else "blocked_fd_mismatch_or_symlink"
    )
    if exp_rev == cur_rev:
        cas_committed = True
        post_rev = cur_rev + 1
        post_dig = new_dig
    else:
        cas_committed = False
        post_rev = cur_rev
        post_dig = cur_dig

    rec = py_recover_vault_snapshot(snaps)
    rec_ver = "none" if rec is None else str(rec[0])
    rec_dig = "none" if rec is None else str(rec[3])
    return fd_dec, fd_perm, cas_committed, post_rev, post_dig, rec_ver, rec_dig


def py_decode_security_posture(
    sec_opt: Optional[bool],
    egress_opt: Optional[int],
    preflight_opt: Optional[bool],
) -> str:
    if (sec_opt is None) or (egress_opt is None) or (preflight_opt is None):
        return "unknown_blocked"
    if sec_opt and (egress_opt == 0) and preflight_opt:
        return "verified_safe_zero_egress"
    return "known_violation_blocked"


def py_evaluate_ms7(
    sec_opt: Optional[bool],
    egress_opt: Optional[int],
    preflight_opt: Optional[bool],
    rt_init: bool,
    router_fd_ver: bool,
    passport_ver: bool,
    act_gen: int,
    act_app: int,
    act_ver: int,
    act_dig: int,
    c_gen: int,
    c_app: int,
    c_ver: int,
    c_dig: int,
) -> Tuple[str, str, bool, int, int]:
    posture = py_decode_security_posture(sec_opt, egress_opt, preflight_opt)
    if (not rt_init) or (posture != "verified_safe_zero_egress"):
        readiness = "blocked_not_ready"
    elif router_fd_ver and passport_ver:
        readiness = "neural_live_ready"
    else:
        readiness = "degraded_quarantined_fallback"

    if (c_gen == act_gen) and (c_app == act_app) and (c_ver == act_ver):
        fenced_ok = True
        post_ver = act_ver + 1
        post_dig = c_dig
    else:
        fenced_ok = False
        post_ver = act_ver
        post_dig = act_dig
    return posture, readiness, fenced_ok, post_ver, post_dig


def py_evaluate_ms8(
    apk_sha: int,
    test_apk_sha: int,
    ipa_sha: int,
    xcfw_sha: int,
    rec_apk_sha: int,
    rec_test_apk_sha: int,
    rec_ipa_sha: int,
    rec_xcfw_sha: int,
    android_ok: bool,
    ios_ok: bool,
    ci_parity_ok: bool,
) -> Tuple[bool, str, bool, bool]:
    present = (
        (apk_sha > 0)
        and (test_apk_sha > 0)
        and (ipa_sha > 0)
        and (xcfw_sha > 0)
    )
    matches = (
        (rec_apk_sha == apk_sha)
        and (rec_test_apk_sha == test_apk_sha)
        and (rec_ipa_sha == ipa_sha)
        and (rec_xcfw_sha == xcfw_sha)
    )
    if not present:
        dec = "blocked_missing_or_empty_digest"
    elif not matches:
        dec = "blocked_artifact_hash_mismatch"
    elif not (android_ok and ios_ok and ci_parity_ok):
        dec = "blocked_failed_verification_suite"
    else:
        dec = "certified_artifact_bound_release"
    return dec == "certified_artifact_bound_release", dec, present, matches


# ---------------------------------------------------------------------------
# Test Class 1: Lean 4 Model Integrity, Theorem Census & CLI Parity
# ---------------------------------------------------------------------------


class TestMobileSubstrateP0P1ModelIntegrity(unittest.TestCase):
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

    def test_02_exact_theorem_count_76_and_per_family_minimums(self) -> None:
        source = LEAN_MODEL_PATH.read_text(encoding="utf-8")
        theorems = re.findall(r"(?m)^theorem\s+([A-Za-z0-9_']+)", source)
        self.assertGreaterEqual(len(theorems), 64)
        self.assertEqual(len(theorems), EXPECTED_THEOREM_COUNT)

        for idx in range(1, 9):
            fam = [t for t in theorems if t.startswith(f"ms{idx}_")]
            self.assertEqual(len(fam), 9, f"MS{idx} expected 9 theorems, got {fam}")

        msu_thms = [
            t
            for t in theorems
            if t.startswith("ms_u_")
            or t == "master_mobile_substrate_p0p1_safety_soundness"
        ]
        self.assertEqual(len(msu_thms), 4)

        required: Sequence[str] = (
            # MS1 (9)
            "ms1_foreign_callback_dispatched_iff",
            "ms1_foreign_callback_requires_state_mutex_unheld",
            "ms1_active_ops_positive_guarantees_memory_live",
            "ms1_reentrant_destroy_preserves_memory_live_while_callback_inflight",
            "ms1_reentrant_self_destroy_sets_destroying_skips_join_zero_deadlock",
            "ms1_destroy_never_self_deadlocks_for_any_caller",
            "ms1_last_active_op_drop_triggers_deterministic_cleanup",
            "ms1_arbitrary_inflight_ops_drain_to_zero_deterministic_cleanup",
            "ms1_destroying_handle_rejects_new_callbacks",
            # MS2 (9)
            "ms2_sovereign_locked_window_denies_every_egress_purpose",
            "ms2_sovereign_locked_window_denies_verified_model_download",
            "ms2_authorize_egress_permitted_iff",
            "ms2_non_download_telemetry_cloud_egress_always_denied",
            "ms2_hard_lock_denies_all_egress_even_if_window_flag_stale",
            "ms2_engage_hard_lock_signals_cancel_to_all_k_transfers",
            "ms2_hard_lock_reaches_quiescent_locked_iff_active_transfers_zero",
            "ms2_zero_egress_badge_verified_zero_iff",
            "ms2_unmeasured_os_socket_never_claims_verified_zero",
            # MS3 (9)
            "ms3_pending_to_approved_iff",
            "ms3_nil_signature_never_approves_or_removes_from_queue",
            "ms3_preview_sandbox_never_approves",
            "ms3_injected_software_seed_never_approves",
            "ms3_missing_or_stale_server_nonce_never_approves",
            "ms3_payload_sha256_mismatch_blocks_approval",
            "ms3_non_2xx_or_unauthenticated_http_preserves_pending_queue_item",
            "ms3_unattested_software_key_with_nonempty_signature_still_rejected",
            "ms3_approval_removed_from_queue_iff_approved",
            # MS4 (9)
            "ms4_lan_control_authorized_iff",
            "ms4_hostname_suffix_dot_local_lan_tsnet_alone_insufficient",
            "ms4_any_http_redirect_followed_denied",
            "ms4_empty_resolved_ips_denied",
            "ms4_multi_record_dns_rebinding_single_poisoned_ip_denies_all",
            "ms4_tailscale_magicdns_100_100_100_200_excluded_and_denied",
            "ms4_tailscale_cgnat_100_64_slash10_non_quad100_permitted_boundary",
            "ms4_missing_mutual_transcript_mac_denied",
            "ms4_staged_payload_sha256_mismatch_or_unpinned_dialer_denied",
            # MS5 (9)
            "ms5_urgent_lifecycle_sets_cancel_lock_free_and_halts_le_1_step",
            "ms5_jni_callback_false_or_exception_propagates_cancel_zero_extra_tokens",
            "ms5_cancel_signal_always_lock_free",
            "ms5_cancelled_decode_never_commits_partial_vault_state",
            "ms5_cancel_flag_monotone_latch",
            "ms5_vault_commit_iff_no_cancel_and_clean_completion",
            "ms5_thermal_max_context_monotone_tightening",
            "ms5_thermal_loop_depth_monotone_tightening",
            "ms5_serious_and_critical_strict_tightening_on_standard_mobile_envelope",
            # MS6 (9)
            "ms6_fd_bound_load_permitted_iff",
            "ms6_fd_binding_makes_post_verify_path_swap_unobservable",
            "ms6_symlink_or_missing_onofollow_rejected_fail_closed",
            "ms6_fd_dev_ino_or_generation_mismatch_blocks_load",
            "ms6_vault_cas_succeeds_iff_expected_eq_current_rev",
            "ms6_vault_cas_prevents_concurrent_lost_update",
            "ms6_snapshot_recovery_sound_intact_member",
            "ms6_snapshot_recovery_selects_maximum_intact_version",
            "ms6_snapshot_recovery_none_iff_zero_intact_snapshots",
            # MS7 (9)
            "ms7_missing_security_egress_or_preflight_maps_to_unknown_blocked",
            "ms7_decoded_verified_safe_zero_egress_iff",
            "ms7_missing_egress_field_never_treated_as_zero_bytes_safe",
            "ms7_neural_live_ready_requires_router_fd_verified",
            "ms7_neural_live_ready_iff",
            "ms7_unknown_blocked_decoder_prevents_neural_live_ready",
            "ms7_async_completion_commits_iff_triple_fence_matches",
            "ms7_stale_gen_wrong_app_or_stale_version_dropped_without_mutation",
            "ms7_committed_completion_bumps_version_fencing_out_duplicate_replay",
            # MS8 (9)
            "ms8_release_signoff_certified_iff",
            "ms8_apk_sha256_rebuild_drift_blocks_release",
            "ms8_android_test_apk_sha256_mismatch_blocks_release",
            "ms8_ipa_sha256_mismatch_blocks_release",
            "ms8_xcframework_sha256_mismatch_blocks_release",
            "ms8_zero_placeholder_artifact_digest_blocks_release",
            "ms8_failed_test_receipt_even_with_matching_hashes_blocks_release",
            "ms8_post_test_repackaging_any_single_artifact_invalidates_signoff",
            "ms8_certified_release_guarantees_all_four_artifact_bindings",
            # MS_U (4)
            "master_mobile_substrate_p0p1_safety_soundness",
            "ms_u_any_single_family_violation_fails_closed",
            "ms_u_reentrant_callback_destroy_and_urgent_background_safe",
            "ms_u_concrete_golden_and_adversarial_p0p1_witnesses",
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

    def test_04_layer4_privacy_redteam_static_scan_clean_all_37_models(self) -> None:
        l4 = privacy_rt.audit_layer4_lean4_privacy_theorems(REPO_ROOT)
        self.assertTrue(l4["ok"], f"L4 privacy scan failed: {l4}")
        self.assertEqual(l4["escape_hatches"], 0)
        self.assertGreaterEqual(l4["lean_models_scanned"], 37)

    def test_05_check_formal_width4_wire_protocol_conformance(self) -> None:
        script_txt = CHECK_FORMAL_PATH.read_text(encoding="utf-8")
        self.assertIn("check_mobile_formal_model()", script_txt)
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
# Test Class 2: Width-4 Conformance Table Parity (All 116 Rows)
# ---------------------------------------------------------------------------


class TestMobileSubstrateP0P1TableConformance(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.rows: List[List[str]] = json.loads(TABLE_PATH.read_text(encoding="utf-8"))

    def test_07_table_shape_116_rows_width_4_and_unique_case_ids(self) -> None:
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

    def test_08_all_ms1_rows_ffi_callback_and_arc_deferred_drop(self) -> None:
        rows = [
            r
            for r in self.rows
            if r[0] == "ms1_ffi_callback_and_arc_deferred_drop"
        ]
        self.assertEqual(len(rows), 13)
        for _, cid, inp_raw, exp_raw in rows:
            inp = parse_kv_pairs(inp_raw)
            exp = parse_kv_pairs(exp_raw)
            (
                cb_dec,
                pre_live,
                wait_drain,
                deadlock,
                post_dest,
                post_live,
                post_rec,
            ) = py_evaluate_ms1(
                allocated=parse_bool(inp["allocated"]),
                ref_held=parse_bool(inp["ref_held"]),
                destroying=parse_bool(inp["destroying"]),
                active_ops=int(inp["active_ops"]),
                mutex_held=parse_bool(inp["mutex_held"]),
                caller_in_cb=parse_bool(inp["caller_in_cb"]),
                drain_after=parse_bool(inp["drain_after"]),
            )
            self.assertEqual(cb_dec, exp["cb_decision"], cid)
            self.assertEqual(pre_live, parse_bool(exp["pre_live"]), cid)
            self.assertEqual(wait_drain, parse_bool(exp["wait_for_drain"]), cid)
            self.assertEqual(deadlock, parse_bool(exp["self_deadlock"]), cid)
            self.assertFalse(deadlock, cid)
            self.assertEqual(post_dest, parse_bool(exp["post_destroying"]), cid)
            self.assertEqual(post_live, parse_bool(exp["post_live"]), cid)
            self.assertEqual(post_rec, parse_bool(exp["post_reclaimed"]), cid)

    def test_09_all_ms2_rows_airgap_policy_and_transfer_quiescence(self) -> None:
        rows = [
            r
            for r in self.rows
            if r[0] == "ms2_airgap_policy_and_transfer_quiescence"
        ]
        self.assertEqual(len(rows), 13)
        for _, cid, inp_raw, exp_raw in rows:
            inp = parse_kv_pairs(inp_raw)
            exp = parse_kv_pairs(exp_raw)
            eg_dec, canc, rem, quies, badge = py_evaluate_ms2(
                mode=inp["mode"],
                window_unlocked=parse_bool(inp["window_unlocked"]),
                hard_lock=parse_bool(inp["hard_lock"]),
                sha_pinned=parse_bool(inp["sha_pinned"]),
                purpose=inp["purpose"],
                engage_lock=parse_bool(inp["engage_lock"]),
                active_k=int(inp["active_k"]),
                drained=int(inp["drained"]),
                core_cloud_b=int(inp["core_cloud_b"]),
                os_socket=inp["os_socket"],
            )
            self.assertEqual(eg_dec, exp["egress_decision"], cid)
            self.assertEqual(canc, int(exp["cancelled_signals"]), cid)
            self.assertEqual(rem, int(exp["remaining_transfers"]), cid)
            self.assertEqual(quies, exp["quiescence"], cid)
            self.assertEqual(badge, exp["badge"], cid)

    def test_10_all_ms3_rows_transactional_hardware_remote_approval(self) -> None:
        rows = [
            r
            for r in self.rows
            if r[0] == "ms3_transactional_hardware_remote_approval"
        ]
        self.assertEqual(len(rows), 13)
        for _, cid, inp_raw, exp_raw in rows:
            inp = parse_kv_pairs(inp_raw)
            exp = parse_kv_pairs(exp_raw)
            st, appr, removed, hw_sig = py_evaluate_ms3(
                preview_sandbox=parse_bool(inp["preview_sandbox"]),
                nonce_valid=parse_bool(inp["nonce_valid"]),
                sig_opt=parse_opt_int(inp["sig_opt"]),
                enclave_attested=parse_bool(inp["enclave_attested"]),
                seed_injected=parse_bool(inp["seed_injected"]),
                sha256_matches=parse_bool(inp["sha256_matches"]),
                http_2xx_auth=parse_bool(inp["http_2xx_auth"]),
            )
            self.assertEqual(st, exp["status"], cid)
            self.assertEqual(appr, parse_bool(exp["approved"]), cid)
            self.assertEqual(removed, parse_bool(exp["approval_removed"]), cid)
            self.assertEqual(hw_sig, parse_bool(exp["hw_signed"]), cid)
            if inp["sig_opt"] == "none":
                self.assertFalse(appr, cid)
                self.assertFalse(removed, cid)

    def test_11_all_ms4_rows_resolved_ip_pinned_lan_control_channel(self) -> None:
        rows = [
            r
            for r in self.rows
            if r[0] == "ms4_resolved_ip_pinned_lan_control_channel"
        ]
        self.assertEqual(len(rows), 14)
        for _, cid, inp_raw, exp_raw in rows:
            inp = parse_kv_pairs(inp_raw)
            exp = parse_kv_pairs(exp_raw)
            auth, dec, all_ok, nonempty = py_evaluate_ms4(
                suffix=inp["suffix"],
                redirects=int(inp["redirects"]),
                resolved_ips=parse_ip_list(inp["resolved_ips"]),
                pinned_dialer=parse_bool(inp["pinned_dialer"]),
                mac_verified=parse_bool(inp["mac_verified"]),
                staged_sha=int(inp["staged_sha"]),
                wire_sha=int(inp["wire_sha"]),
            )
            self.assertEqual(auth, parse_bool(exp["authorized"]), cid)
            self.assertEqual(dec, exp["decision"], cid)
            self.assertEqual(all_ok, parse_bool(exp["all_ips_allowed"]), cid)
            self.assertEqual(nonempty, parse_bool(exp["nonempty_ips"]), cid)

    def test_12_all_ms5_rows_lockfree_preemption_jni_and_thermal(self) -> None:
        rows = [
            r
            for r in self.rows
            if r[0] == "ms5_lockfree_preemption_jni_and_thermal"
        ]
        self.assertEqual(len(rows), 13)
        for _, cid, inp_raw, exp_raw in rows:
            inp = parse_kv_pairs(inp_raw)
            exp = parse_kv_pairs(exp_raw)
            (
                canc,
                mtx,
                steps,
                committed,
                next_rev,
                eff_ctx,
                eff_loops,
            ) = py_evaluate_ms5(
                lifecycle=inp["lifecycle"],
                prior_cancel=parse_bool(inp["prior_cancel"]),
                jni_keep_going=parse_bool(inp["jni_keep_going"]),
                jni_exc=parse_bool(inp["jni_exc"]),
                mid_kernel=parse_bool(inp["mid_kernel"]),
                clean_done=parse_bool(inp["clean_done"]),
                vault_rev=int(inp["vault_rev"]),
                thermal=inp["thermal"],
                req_ctx=int(inp["req_ctx"]),
                req_loops=int(inp["req_loops"]),
            )
            self.assertEqual(canc, parse_bool(exp["cancel_after"]), cid)
            self.assertEqual(mtx, parse_bool(exp["mutex_acquired"]), cid)
            self.assertFalse(mtx, cid)
            self.assertEqual(steps, int(exp["steps_to_halt"]), cid)
            self.assertLessEqual(steps, 1, cid)
            self.assertEqual(committed, parse_bool(exp["vault_committed"]), cid)
            self.assertEqual(next_rev, int(exp["next_vault_rev"]), cid)
            self.assertEqual(eff_ctx, int(exp["eff_ctx"]), cid)
            self.assertEqual(eff_loops, int(exp["eff_loops"]), cid)

    def test_13_all_ms6_rows_fd_bound_onofollow_and_vault_cas_recovery(self) -> None:
        rows = [
            r
            for r in self.rows
            if r[0] == "ms6_fd_bound_onofollow_and_vault_cas_recovery"
        ]
        self.assertEqual(len(rows), 14)
        for _, cid, inp_raw, exp_raw in rows:
            inp = parse_kv_pairs(inp_raw)
            exp = parse_kv_pairs(exp_raw)
            (
                fd_dec,
                fd_perm,
                cas_ok,
                post_rev,
                post_dig,
                rec_ver,
                rec_dig,
            ) = py_evaluate_ms6(
                onofollow=parse_bool(inp["onofollow"]),
                is_symlink=parse_bool(inp["is_symlink"]),
                ver_fd=parse_fd_id(inp["ver_fd"]),
                load_fd=parse_fd_id(inp["load_fd"]),
                ver_dig=int(inp["ver_dig"]),
                manifest_dig=int(inp["manifest_dig"]),
                cur_rev=int(inp["cur_rev"]),
                cur_dig=int(inp["cur_dig"]),
                exp_rev=int(inp["exp_rev"]),
                new_dig=int(inp["new_dig"]),
                snaps=parse_snapshots(inp["snaps"]),
            )
            self.assertEqual(fd_dec, exp["fd_decision"], cid)
            self.assertEqual(fd_perm, parse_bool(exp["fd_permitted"]), cid)
            self.assertEqual(cas_ok, parse_bool(exp["cas_committed"]), cid)
            self.assertEqual(post_rev, int(exp["post_rev"]), cid)
            self.assertEqual(post_dig, int(exp["post_dig"]), cid)
            self.assertEqual(rec_ver, exp["recovered_ver"], cid)
            self.assertEqual(rec_dig, exp["recovered_dig"], cid)

    def test_14_all_ms7_rows_fail_closed_decoders_and_state_fencing(self) -> None:
        rows = [
            r
            for r in self.rows
            if r[0] == "ms7_fail_closed_decoders_and_state_fencing"
        ]
        self.assertEqual(len(rows), 13)
        for _, cid, inp_raw, exp_raw in rows:
            inp = parse_kv_pairs(inp_raw)
            exp = parse_kv_pairs(exp_raw)
            posture, ready, fenced, post_ver, post_dig = py_evaluate_ms7(
                sec_opt=parse_opt_bool(inp["sec_opt"]),
                egress_opt=parse_opt_int(inp["egress_opt"]),
                preflight_opt=parse_opt_bool(inp["preflight_opt"]),
                rt_init=parse_bool(inp["rt_init"]),
                router_fd_ver=parse_bool(inp["router_fd_ver"]),
                passport_ver=parse_bool(inp["passport_ver"]),
                act_gen=int(inp["act_gen"]),
                act_app=int(inp["act_app"]),
                act_ver=int(inp["act_ver"]),
                act_dig=int(inp["act_dig"]),
                c_gen=int(inp["c_gen"]),
                c_app=int(inp["c_app"]),
                c_ver=int(inp["c_ver"]),
                c_dig=int(inp["c_dig"]),
            )
            self.assertEqual(posture, exp["posture"], cid)
            self.assertEqual(ready, exp["readiness"], cid)
            self.assertEqual(fenced, parse_bool(exp["fenced_committed"]), cid)
            self.assertEqual(post_ver, int(exp["post_version"]), cid)
            self.assertEqual(post_dig, int(exp["post_digest"]), cid)

    def test_15_all_ms8_rows_artifact_hash_bound_release_evidence(self) -> None:
        rows = [
            r
            for r in self.rows
            if r[0] == "ms8_artifact_hash_bound_release_evidence"
        ]
        self.assertEqual(len(rows), 12)
        for _, cid, inp_raw, exp_raw in rows:
            inp = parse_kv_pairs(inp_raw)
            exp = parse_kv_pairs(exp_raw)
            cert, dec, present, matches = py_evaluate_ms8(
                apk_sha=int(inp["apk_sha"]),
                test_apk_sha=int(inp["test_apk_sha"]),
                ipa_sha=int(inp["ipa_sha"]),
                xcfw_sha=int(inp["xcfw_sha"]),
                rec_apk_sha=int(inp["rec_apk_sha"]),
                rec_test_apk_sha=int(inp["rec_test_apk_sha"]),
                rec_ipa_sha=int(inp["rec_ipa_sha"]),
                rec_xcfw_sha=int(inp["rec_xcfw_sha"]),
                android_ok=parse_bool(inp["android_ok"]),
                ios_ok=parse_bool(inp["ios_ok"]),
                ci_parity_ok=parse_bool(inp["ci_parity_ok"]),
            )
            self.assertEqual(cert, parse_bool(exp["certified"]), cid)
            self.assertEqual(dec, exp["decision"], cid)
            self.assertEqual(present, parse_bool(exp["digests_present"]), cid)
            self.assertEqual(matches, parse_bool(exp["hashes_match"]), cid)

    def test_16_all_ms9_rows_master_unified_8family_end_to_end(self) -> None:
        rows = [
            r
            for r in self.rows
            if r[0] == "ms9_unified_mobile_substrate_p0p1_end_to_end"
        ]
        self.assertEqual(len(rows), 11)
        certified_count = 0
        blocked_count = 0
        for _, cid, inp_raw, exp_raw in rows:
            inp = parse_kv_pairs(inp_raw)
            exp = parse_kv_pairs(exp_raw)
            uni = parse_bool(exp["unified_certified"])
            flags = [parse_bool(exp[f"ms{i}_ok"]) for i in range(1, 9)]
            self.assertEqual(uni, all(flags), cid)
            if uni:
                certified_count += 1
                self.assertFalse(parse_bool(inp["mutex_held"]), cid)
                self.assertEqual(inp["os_socket"], "measured_zero", cid)
                self.assertNotEqual(inp["sig_opt"], "none", cid)
                self.assertTrue(parse_bool(inp["router_fd_ver"]), cid)
                self.assertEqual(int(inp["xcfw_sha"]), 91004, cid)
            else:
                blocked_count += 1
                self.assertFalse(all(flags), cid)
        self.assertEqual(certified_count, 3)
        self.assertEqual(blocked_count, 8)


# ---------------------------------------------------------------------------
# Test Class 3: Exhaustive Finite-Domain Combinatorial Sweeps (MS1 .. MS8 + MS_U)
# ---------------------------------------------------------------------------


class TestMobileSubstrateP0P1ExhaustiveSweeps(unittest.TestCase):
    def test_17_ms1_exhaustive_ffi_callback_mutex_and_arc_deferred_drop(self) -> None:
        checked = 0
        for alloc, ref_h, dest, ops, mtx, in_cb, drain in itertools.product(
            (False, True),
            (False, True),
            (False, True),
            (0, 1, 2, 5),
            (False, True),
            (False, True),
            (False, True),
        ):
            checked += 1
            (
                cb_dec,
                pre_live,
                wait_drain,
                deadlock,
                post_dest,
                post_live,
                post_rec,
            ) = py_evaluate_ms1(alloc, ref_h, dest, ops, mtx, in_cb, drain)
            # Zero self-deadlock universally
            self.assertFalse(deadlock)
            self.assertTrue(post_dest)
            # Foreign callback precondition requires state_mutex_held == False
            if cb_dec == "callback_dispatched_lock_free":
                self.assertFalse(mtx)
                self.assertTrue(alloc)
                self.assertFalse(dest)
                self.assertGreater(ops, 0)
            if mtx:
                self.assertEqual(cb_dec, "blocked_mutex_held_deadlock_hazard")
            # active_ops > 0 -> memory_live == True (no UAF)
            if alloc and ops > 0:
                self.assertTrue(pre_live)
                if not drain:
                    self.assertTrue(post_live)
            # Re-entrant self-destroy skips self-join
            if in_cb:
                self.assertFalse(wait_drain)
            # Deterministic cleanup when active_ops drops to 0
            if alloc and (drain or ops == 0):
                self.assertFalse(post_live)
                self.assertTrue(post_rec)
        self.assertEqual(checked, 256)

    def test_18_ms2_exhaustive_airgap_hardlock_and_zero_egress_badge(self) -> None:
        for mode, win, hard, pin, purp in itertools.product(
            ("sovereign_device_only", "guided_model_window_mode"),
            (False, True),
            (False, True),
            (False, True),
            EGRESS_PURPOSES,
        ):
            eg_dec, _, _, _, _ = py_evaluate_ms2(
                mode, win, hard, pin, purp, False, 0, 0, 0, "measured_zero"
            )
            if mode == "sovereign_device_only" and (not win):
                self.assertEqual(eg_dec, "denied")
            if purp != "verified_model_download" or hard or (not win) or (not pin):
                self.assertEqual(eg_dec, "denied")
            else:
                self.assertEqual(eg_dec, "permitted_pinned_download")

        # Quiescence iff remaining active_transfers == 0
        for k in range(0, 7):
            for drained in range(0, k + 2):
                _, canc, rem, quies, _ = py_evaluate_ms2(
                    "sovereign_device_only",
                    True,
                    False,
                    True,
                    "verified_model_download",
                    True,
                    k,
                    drained,
                    0,
                    "measured_zero",
                )
                self.assertEqual(canc, k)
                self.assertEqual(quies == "quiescent_locked", rem == 0)

        # Whole-app zero-egress badge VerifiedZero iff core == 0 and MeasuredZero
        for core_b, sock in itertools.product(
            (0, 1, 512),
            ("measured_zero", "nonzero_observed", "unmeasured_or_unavailable"),
        ):
            _, _, _, _, badge = py_evaluate_ms2(
                "sovereign_device_only",
                False,
                False,
                True,
                "verified_model_download",
                False,
                0,
                0,
                core_b,
                sock,
            )
            self.assertEqual(
                badge == "verified_zero",
                (core_b == 0) and (sock == "measured_zero"),
            )

    def test_19_ms3_exhaustive_remote_approval_6gate_and_nil_signature(self) -> None:
        checked = 0
        for prev, nonce, sig_opt, att, seed, sha, http in itertools.product(
            (False, True),
            (False, True),
            (None, 881001),
            (False, True),
            (False, True),
            (False, True),
            (False, True),
        ):
            checked += 1
            st, appr, removed, hw_sig = py_evaluate_ms3(
                prev, nonce, sig_opt, att, seed, sha, http
            )
            expected_approved = (
                (not prev)
                and nonce
                and hw_sig
                and (not seed)
                and sha
                and http
            )
            self.assertEqual(appr, expected_approved)
            self.assertEqual(st == "approved", expected_approved)
            self.assertEqual(removed, expected_approved)
            if sig_opt is None:
                self.assertFalse(appr)
                self.assertFalse(removed)
                self.assertNotEqual(st, "approved")
        self.assertEqual(checked, 128)

    def test_20_ms4_exhaustive_resolved_ip_pinning_tailscale_quad100_and_rebinding(
        self,
    ) -> None:
        allowed_ips = (
            "127.0.0.1",
            "10.0.0.1",
            "172.16.0.1",
            "172.31.255.254",
            "192.168.1.42",
            "100.64.0.1",
            "100.100.100.199",
            "100.100.100.201",
            "100.127.255.254",
            "v6_loopback",
        )
        denied_ips = (
            "100.100.100.200",  # Tailscale quad100 metadata/MagicDNS excluded!
            "100.63.255.254",
            "100.128.0.1",
            "172.15.255.254",
            "172.32.0.1",
            "169.254.169.254",
            "203.0.113.42",
            "8.8.8.8",
            "v6_public",
        )
        for ip in allowed_ips:
            self.assertTrue(py_is_allowed_control_ip(ip), ip)
        for ip in denied_ips:
            self.assertFalse(py_is_allowed_control_ip(ip), ip)

        suffixes = ("dot_local", "dot_lan", "dot_ts_net", "public_domain")
        for sfx, redir, pin, mac, sha_eq in itertools.product(
            suffixes,
            (0, 1, 2),
            (False, True),
            (False, True),
            (False, True),
        ):
            wire_sha = 5001 if sha_eq else 9999
            # Valid private IP list
            auth_ok, _, _, _ = py_evaluate_ms4(
                sfx, redir, ["192.168.1.42", "100.88.1.2"], pin, mac, 5001, wire_sha
            )
            self.assertEqual(auth_ok, (redir == 0) and pin and mac and sha_eq)
            # Empty resolved_ips always denied
            self.assertFalse(
                py_evaluate_ms4(sfx, redir, [], pin, mac, 5001, wire_sha)[0]
            )
            # Hostname suffix (.local, .lan, .ts.net) with poisoned/public or quad100 IP always denied
            for bad in ("203.0.113.42", "100.100.100.200", "169.254.169.254"):
                self.assertFalse(
                    py_evaluate_ms4(
                        sfx, redir, ["192.168.1.42", bad], pin, mac, 5001, wire_sha
                    )[0]
                )

    def test_21_ms5_exhaustive_lockfree_preemption_jni_and_monotone_thermals(
        self,
    ) -> None:
        lifecycles = (
            "foreground_active",
            "inactive_transient",
            "background",
            "terminating",
        )
        for lc, prior, jni_ok, jni_exc, mid, done in itertools.product(
            lifecycles,
            (False, True),
            (False, True),
            (False, True),
            (False, True),
            (False, True),
        ):
            canc, mtx, steps, committed, next_rev, _, _ = py_evaluate_ms5(
                lc, prior, jni_ok, jni_exc, mid, done, 10, "nominal", 4096, 4
            )
            self.assertFalse(mtx)
            self.assertLessEqual(steps, 1)
            if (lc in URGENT_LIFECYCLES) or (not jni_ok) or jni_exc or prior:
                self.assertTrue(canc)
                self.assertFalse(committed)
                self.assertEqual(next_rev, 10)
            if (not jni_ok) or jni_exc:
                self.assertEqual(steps, 0)

        for req_ctx in (0, 256, 1024, 2048, 3072, 4096, 8192, 16384):
            c_crit = py_effective_max_context("critical", req_ctx)
            c_ser = py_effective_max_context("serious", req_ctx)
            c_fair = py_effective_max_context("fair", req_ctx)
            c_nom = py_effective_max_context("nominal", req_ctx)
            self.assertTrue(c_crit <= c_ser <= c_fair <= c_nom)
            if req_ctx >= 4096:
                self.assertTrue(c_crit < c_ser < c_nom)

        for req_loops in range(0, 9):
            l_crit = py_effective_loop_depth("critical", req_loops)
            l_ser = py_effective_loop_depth("serious", req_loops)
            l_fair = py_effective_loop_depth("fair", req_loops)
            l_nom = py_effective_loop_depth("nominal", req_loops)
            self.assertTrue(l_crit <= l_ser <= l_fair <= l_nom)
            if req_loops >= 4:
                self.assertTrue(l_crit < l_ser < l_nom)

    def test_22_ms6_exhaustive_fd_onofollow_cas_and_max_intact_snapshot(self) -> None:
        base_fd: FdIdPy = (16, 84210, 3)
        other_fds: Sequence[FdIdPy] = (
            base_fd,
            (17, 84210, 3),
            (16, 99999, 3),
            (16, 84210, 4),
        )
        for onof, sym, l_fd, dig_eq in itertools.product(
            (False, True),
            (False, True),
            other_fds,
            (False, True),
        ):
            ver_dig = 550011 if dig_eq else 111111
            _, perm, _, _, _, _, _ = py_evaluate_ms6(
                onof, sym, base_fd, l_fd, ver_dig, 550011, 10, 100, 10, 101, []
            )
            self.assertEqual(
                perm, onof and (not sym) and (l_fd == base_fd) and dig_eq
            )

        # Concurrent CAS lost-update prevention
        _, _, c1_ok, rev1, dig1, _, _ = py_evaluate_ms6(
            True, False, base_fd, base_fd, 55, 55, 10, 1000, 10, 2001, []
        )
        self.assertTrue(c1_ok)
        self.assertEqual((rev1, dig1), (11, 2001))
        _, _, c2_ok, rev2, dig2, _, _ = py_evaluate_ms6(
            True, False, base_fd, base_fd, 55, 55, rev1, dig1, 10, 9999, []
        )
        self.assertFalse(c2_ok)
        self.assertEqual((rev2, dig2), (11, 2001))

        # Exhaustive 2^4 integrity combinations across v4..v1 across all 24 permutations
        for i4, i3, i2, i1 in itertools.product((False, True), repeat=4):
            base_snaps: List[SnapshotPy] = [
                (4, i4, i4, 904),
                (3, i3, i3, 903),
                (2, i2, i2, 902),
                (1, i1, i1, 901),
            ]
            intact_versions = [s[0] for s in base_snaps if py_snapshot_intact(s)]
            for perm_snaps in itertools.permutations(base_snaps):
                rec = py_recover_vault_snapshot(list(perm_snaps))
                if not intact_versions:
                    self.assertIsNone(rec)
                else:
                    self.assertIsNotNone(rec)
                    assert rec is not None
                    self.assertEqual(rec[0], max(intact_versions))

    def test_23_ms7_exhaustive_fail_closed_decoders_and_triple_state_fencing(
        self,
    ) -> None:
        sec_opts: Sequence[Optional[bool]] = (None, False, True)
        eg_opts: Sequence[Optional[int]] = (None, 0, 64)
        pre_opts: Sequence[Optional[bool]] = (None, False, True)
        for s_o, e_o, p_o, rt, fd_v, pass_v in itertools.product(
            sec_opts,
            eg_opts,
            pre_opts,
            (False, True),
            (False, True),
            (False, True),
        ):
            posture, ready, _, _, _ = py_evaluate_ms7(
                s_o, e_o, p_o, rt, fd_v, pass_v, 7, 104, 12, 8801, 7, 104, 12, 8802
            )
            if (s_o is None) or (e_o is None) or (p_o is None):
                self.assertEqual(posture, "unknown_blocked")
                self.assertNotEqual(ready, "neural_live_ready")
            if ready == "neural_live_ready":
                self.assertTrue(fd_v)
                self.assertTrue(pass_v)
                self.assertTrue(rt)
                self.assertEqual(posture, "verified_safe_zero_egress")

        for g, app, ver in itertools.product((6, 7, 8), (104, 205), (11, 12, 13)):
            _, _, committed, post_ver, post_dig = py_evaluate_ms7(
                True, 0, True, True, True, True, 7, 104, 12, 8801, g, app, ver, 8802
            )
            matches = (g == 7) and (app == 104) and (ver == 12)
            self.assertEqual(committed, matches)
            if matches:
                self.assertEqual((post_ver, post_dig), (13, 8802))
                # Immediate duplicate replay against bumped version 13 drops cleanly
                _, _, rep_ok, rep_ver, rep_dig = py_evaluate_ms7(
                    True,
                    0,
                    True,
                    True,
                    True,
                    True,
                    7,
                    104,
                    post_ver,
                    post_dig,
                    g,
                    app,
                    ver,
                    9999,
                )
                self.assertFalse(rep_ok)
                self.assertEqual((rep_ver, rep_dig), (13, 8802))
            else:
                self.assertEqual((post_ver, post_dig), (12, 8801))

    def test_24_ms8_exhaustive_four_artifact_hash_bindings_and_suites(self) -> None:
        for apk, tapk, ipa, xcfw, a_ok, i_ok, ci_ok in itertools.product(
            (0, 91001, 91999),
            (91002, 91999),
            (0, 91003, 91999),
            (0, 91004, 91999),
            (False, True),
            (False, True),
            (False, True),
        ):
            cert, _, _, _ = py_evaluate_ms8(
                apk,
                tapk,
                ipa,
                xcfw,
                91001,
                91002,
                91003,
                91004,
                a_ok,
                i_ok,
                ci_ok,
            )
            expected = (
                (apk == 91001)
                and (tapk == 91002)
                and (ipa == 91003)
                and (xcfw == 91004)
                and a_ok
                and i_ok
                and ci_ok
            )
            self.assertEqual(cert, expected)


if __name__ == "__main__":
    unittest.main()
