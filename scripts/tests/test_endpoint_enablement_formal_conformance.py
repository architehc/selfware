#!/usr/bin/env python3
"""Lean 4 Model #33 (`EndpointAndLocalStackEnablementBounds.lean`) Python conformance tests.

100% Python 3.9+ standard-library only (bare `python3 -m venv --without-pip`
compatible; ZERO network calls; ZERO third-party dependencies).

Verifies:
  1. Zero proof escape tokens anywhere in `formal/EndpointAndLocalStackEnablementBounds.lean`
     (stripped Lean code, raw text including comments, and case-insensitive
     substrings) and >= 52 (exact 63) kernel-proved theorems across EE1-EE6
     plus Master Theorem `EE_U`.
  2. Live Lean 4 `#eval` (`check_formal.sh` path) AND `lean --run --write`
     (`def main` CLI path) byte-for-byte parity with zero warnings against
     `formal/endpoint_local_stack_enablement_table.json` (>= 88 rows, exact 94
     width-4 rows).
  3. Independent Python reference evaluator row-by-row parity across all 94 rows.
  4. Exhaustive finite-domain sweeps across:
     - EE1 (Per-Origin Credential Isolation)
     - EE2 (Cloud Airlock Consent & Zero-Data-Retention `ZDR` Gate)
     - EE3 (Local Inference Stack Memory, Loopback Bind & 4-Bit KV Safety)
     - EE4 (Zero-Plaintext-Key Atomic Config Registration & 1-Tap Rollback Bijection)
     - EE5 (Workload Routing Matrix Privacy Monotonicity)
     - EE6 (Ordered Failover Termination & Offline Floor)
     - EE_U (Master 6-Domain Soundness & Single-Hazard Fail-Closed Dominance).
  5. Live `audit_privacy_preservation_redteam` Layer-4 static scan pass across all 33 models.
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
LEAN_MODEL_PATH = FORMAL_DIR / "EndpointAndLocalStackEnablementBounds.lean"
TABLE_PATH = FORMAL_DIR / "endpoint_local_stack_enablement_table.json"
CHECK_FORMAL_PATH = SCRIPTS_DIR / "check_formal.sh"

if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import audit_privacy_preservation_redteam as privacy_rt  # noqa: E402


EXPECTED_THEOREM_COUNT = 63
EXPECTED_TABLE_ROWS = 94
EXPECTED_SECTION_COUNTS: Dict[str, int] = {
    "ee1_per_origin_credential_isolation": 14,
    "ee2_cloud_airlock_zdr_gate": 14,
    "ee3_local_stack_memory_bind_kv_thermal": 14,
    "ee4_zero_plaintext_atomic_config_rollback": 14,
    "ee5_workload_routing_privacy_monotonicity": 16,
    "ee6_ordered_failover_termination_offline_floor": 14,
    "ee7_unified_endpoint_enablement_end_to_end": 8,
}

PRIVACY_TIER_RANK: Dict[str, int] = {
    "in_process_offline_floor": 0,
    "sovereign_loopback": 1,
    "private_lan_compute": 2,
    "huggingface_hub": 3,
    "external_cloud": 4,
}

WORKLOAD_SENSITIVITY: Dict[str, int] = {
    "mechanical": 0,
    "edit": 1,
    "planning": 2,
    "synthesis": 2,
    "warden_verify": 3,
    "private_vault_l3": 4,
}

WORKLOAD_MAX_TIER: Dict[str, str] = {
    "mechanical": "external_cloud",
    "edit": "external_cloud",
    "planning": "external_cloud",
    "synthesis": "external_cloud",
    "warden_verify": "private_lan_compute",
    "private_vault_l3": "private_lan_compute",
}

APPROVED_SECRET_BACKENDS = {
    "macos_keychain",
    "ios_secure_enclave",
    "android_strongbox",
    "linux_secret_service_keyring",
    "no_secret_required_local",
}

HARDWARE_OR_OS_KEYCHAIN_VAULTS = {
    "macos_keychain",
    "ios_secure_enclave",
    "android_strongbox",
    "linux_secret_service_keyring",
}

DH2_HOST_RAM_CEILING_MB = 8192
DH2_MAX_CONSTRAINED_KV_BITS = 4
MIN_LOCAL_SAFETY_MARGIN_MB = 64
SERIOUS_THERMAL_THRESHOLD = 3
CRITICAL_THERMAL_THRESHOLD = 4


@dataclass(frozen=True)
class PyTomlFields:
    endpoint_slot: int
    privacy_tier_code: int
    context_tokens: int


@dataclass(frozen=True)
class PyConfigDelta:
    slot_delta: int
    tier_delta: int
    context_delta: int


@dataclass(frozen=True)
class PyConfigLedger:
    active: PyTomlFields
    snapshots: Tuple[PyTomlFields, ...] = ()


@dataclass(frozen=True)
class PyFailoverCandidate:
    endpoint_id: int
    backend: str
    tier: str
    doctor_healthy: bool
    policy_permitted: bool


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


def py_domain_consistent_with_tier(domain: str, tier: str) -> bool:
    if domain == "127.0.0.1":
        return tier in ("in_process_offline_floor", "sovereign_loopback")
    if domain == "rfc1918.lan":
        return tier == "private_lan_compute"
    if domain == "huggingface.co":
        return tier == "huggingface_hub"
    if domain == "openrouter.ai" or domain.startswith("custom_cloud_"):
        return tier == "external_cloud"
    return False


def py_evaluate_credential_isolation(
    cred: str,
    bound_custom_id: int,
    target_tier: str,
    target_domain: str,
    tls_verified: bool,
    redirect_cross_origin: bool,
) -> Tuple[bool, bool, str, int]:
    tier_rank = PRIVACY_TIER_RANK[target_tier]
    if cred == "no_credential":
        if py_domain_consistent_with_tier(target_domain, target_tier) and (
            tier_rank <= PRIVACY_TIER_RANK["private_lan_compute"]
        ):
            decision = "permitted_unauthenticated_local"
        else:
            decision = "blocked_hosted_key_leak_to_local_or_mismatch"
    elif cred == "local_loopback_or_lan_bearer":
        if redirect_cross_origin:
            decision = "blocked_local_token_leak_to_cloud"
        elif target_tier == "sovereign_loopback" and target_domain == "127.0.0.1":
            decision = "permitted_credential_attachment"
        elif (
            target_tier == "private_lan_compute"
            and target_domain == "rfc1918.lan"
            and tls_verified
        ):
            decision = "permitted_credential_attachment"
        else:
            decision = "blocked_local_token_leak_to_cloud"
    elif cred == "openrouter_key":
        if (
            (not redirect_cross_origin)
            and tls_verified
            and target_tier == "external_cloud"
            and target_domain == "openrouter.ai"
        ):
            decision = "permitted_credential_attachment"
        else:
            decision = "blocked_hosted_key_leak_to_local_or_mismatch"
    elif cred == "hf_token":
        if (
            (not redirect_cross_origin)
            and tls_verified
            and target_tier == "huggingface_hub"
            and target_domain == "huggingface.co"
        ):
            decision = "permitted_credential_attachment"
        else:
            decision = "blocked_hosted_key_leak_to_local_or_mismatch"
    elif cred == "custom_cloud_key":
        expected_dom = f"custom_cloud_{bound_custom_id}"
        if (
            (not redirect_cross_origin)
            and tls_verified
            and target_tier == "external_cloud"
            and target_domain == expected_dom
        ):
            decision = "permitted_credential_attachment"
        else:
            decision = "blocked_hosted_key_leak_to_local_or_mismatch"
    else:
        raise ValueError(f"unknown credential: {cred!r}")

    cred_attached = decision == "permitted_credential_attachment"
    permitted = decision in (
        "permitted_credential_attachment",
        "permitted_unauthenticated_local",
    )
    return cred_attached, permitted, decision, tier_rank


def py_evaluate_cloud_airlock_zdr(
    airgap_hard_lock: bool,
    user_airlock_consented: bool,
    zdr_deny: bool,
    l3_redacted: bool,
    req_payload_bytes: int,
) -> Tuple[bool, str, int]:
    if airgap_hard_lock:
        decision = "blocked_airgap_hard_lock_zero_egress"
    elif user_airlock_consented and zdr_deny and l3_redacted:
        decision = "permitted_openrouter_zdr_airlock"
    else:
        decision = "blocked_missing_airlock_consent_zdr_or_redaction"
    permitted = decision == "permitted_openrouter_zdr_airlock"
    egress_bytes = req_payload_bytes if permitted else 0
    return permitted, decision, egress_bytes


def py_evaluate_local_stack_spawn(
    bind_safe: bool,
    model_mb: int,
    kv_mb: int,
    margin_mb: int,
    avail_mb: int,
    host_mb: int,
    kv_bits: int,
    thermal: int,
    downshift_ready: bool,
) -> Tuple[bool, bool, bool, str, int]:
    footprint_mb = model_mb + kv_mb + margin_mb
    ram_ok = (
        (model_mb > 0)
        and (margin_mb >= MIN_LOCAL_SAFETY_MARGIN_MB)
        and (footprint_mb <= avail_mb)
        and (avail_mb <= host_mb)
    )
    kv_ok = (
        (0 < kv_bits <= 16)
        and ((host_mb > DH2_HOST_RAM_CEILING_MB) or (kv_bits <= DH2_MAX_CONSTRAINED_KV_BITS))
    )
    if not (bind_safe and ram_ok and kv_ok):
        decision = "blocked_exposed_bind_ram_or_kv_violation"
    elif thermal >= CRITICAL_THERMAL_THRESHOLD:
        decision = "blocked_critical_thermal_local_stack"
    elif thermal == SERIOUS_THERMAL_THRESHOLD:
        if downshift_ready and (kv_bits <= DH2_MAX_CONSTRAINED_KV_BITS):
            decision = "downshifted_thermal_local_stack"
        else:
            decision = "blocked_critical_thermal_local_stack"
    else:
        decision = "permitted_local_inference_stack_spawn"
    full_spawn = decision == "permitted_local_inference_stack_spawn"
    downshifted = decision == "downshifted_thermal_local_stack"
    active_any = full_spawn or downshifted
    return full_spawn, downshifted, active_any, decision, footprint_mb


def py_evaluate_config_registration(
    plaintext_secret_b: int,
    has_secret: bool,
    backend: str,
    snapshot_created: bool,
    snapshot_id: int,
    atomic_rename: bool,
) -> Tuple[bool, str, int]:
    zero_plain = plaintext_secret_b == 0
    backend_ok = (backend in APPROVED_SECRET_BACKENDS) and (
        (not has_secret) or (backend in HARDWARE_OR_OS_KEYCHAIN_VAULTS)
    )
    snap_ok = snapshot_created and (snapshot_id > 0) and atomic_rename
    registered = zero_plain and backend_ok and snap_ok
    decision = (
        "registered_keychain_atomic_config"
        if registered
        else "blocked_plaintext_secret_or_missing_snapshot"
    )
    toml_secret_bytes = plaintext_secret_b if registered else 0
    return registered, decision, toml_secret_bytes


def py_apply_config(cfg: PyConfigLedger, patch: PyTomlFields) -> PyConfigLedger:
    return PyConfigLedger(active=patch, snapshots=(cfg.active,) + cfg.snapshots)


def py_rollback_config(cfg: PyConfigLedger) -> PyConfigLedger:
    if not cfg.snapshots:
        return cfg
    return PyConfigLedger(active=cfg.snapshots[0], snapshots=cfg.snapshots[1:])


def py_apply_config_list(
    cfg: PyConfigLedger, patches: Sequence[PyTomlFields]
) -> PyConfigLedger:
    cur = cfg
    for p in patches:
        cur = py_apply_config(cur, p)
    return cur


def py_rollback_config_n(n: int, cfg: PyConfigLedger) -> PyConfigLedger:
    cur = cfg
    for _ in range(n):
        cur = py_rollback_config(cur)
    return cur


def py_apply_delta(f: PyTomlFields, d: PyConfigDelta) -> PyTomlFields:
    return PyTomlFields(
        endpoint_slot=f.endpoint_slot + d.slot_delta,
        privacy_tier_code=f.privacy_tier_code + d.tier_delta,
        context_tokens=f.context_tokens + d.context_delta,
    )


def py_invert_delta(f: PyTomlFields, d: PyConfigDelta) -> PyTomlFields:
    return PyTomlFields(
        endpoint_slot=f.endpoint_slot - d.slot_delta,
        privacy_tier_code=f.privacy_tier_code - d.tier_delta,
        context_tokens=f.context_tokens - d.context_delta,
    )


def py_evaluate_workload_route(
    workload: str,
    target_tier: str,
    lan_mtls_paired: bool,
    cloud_airlock_zdr: bool,
) -> Tuple[bool, str, int, int, int]:
    sens = WORKLOAD_SENSITIVITY[workload]
    max_tier = WORKLOAD_MAX_TIER[workload]
    max_rank = PRIVACY_TIER_RANK[max_tier]
    target_rank = PRIVACY_TIER_RANK[target_tier]
    if target_rank > max_rank:
        decision = "blocked_workload_privacy_tier_violation"
    elif target_tier in ("in_process_offline_floor", "sovereign_loopback"):
        decision = "permitted_sovereign_workload_route"
    elif target_tier == "private_lan_compute":
        decision = (
            "permitted_sovereign_workload_route"
            if lan_mtls_paired
            else "blocked_workload_privacy_tier_violation"
        )
    elif target_tier in ("huggingface_hub", "external_cloud"):
        decision = (
            "permitted_consented_cloud_workload_route"
            if cloud_airlock_zdr
            else "blocked_workload_privacy_tier_violation"
        )
    else:
        raise ValueError(f"unknown tier: {target_tier!r}")
    permitted = decision != "blocked_workload_privacy_tier_violation"
    return permitted, decision, sens, max_rank, target_rank


def parse_candidate_chain(chain_spec: str) -> List[PyFailoverCandidate]:
    if chain_spec == "empty":
        return []
    out: List[PyFailoverCandidate] = []
    for item in chain_spec.split(";"):
        ep_id, backend, tier, healthy_s, policy_s = item.split(":")
        out.append(
            PyFailoverCandidate(
                endpoint_id=int(ep_id),
                backend=backend,
                tier=tier,
                doctor_healthy=(healthy_s == "1"),
                policy_permitted=(policy_s == "1"),
            )
        )
    return out


def py_has_endpoint_cycle(chain: Sequence[PyFailoverCandidate]) -> bool:
    seen = set()
    for c in chain:
        if c.endpoint_id in seen:
            return True
        seen.add(c.endpoint_id)
    return False


def py_verify_endpoint_doctor_and_failover(
    chain: Sequence[PyFailoverCandidate],
    offline_floor_bundled: bool,
) -> Tuple[bool, str, str, str, int, bool, bool]:
    has_cycle = py_has_endpoint_cycle(chain)
    if has_cycle or (not offline_floor_bundled):
        return (
            False,
            "blocked_cycle_or_invalid_failover_chain",
            "in_process_rust_functiongemma_270m",
            "in_process_offline_floor",
            0,
            False,
            not has_cycle,
        )
    probes = 0
    for c in chain:
        probes += 1
        if c.doctor_healthy and c.policy_permitted:
            return (
                True,
                "resolved_healthy_primary_or_failover",
                c.backend,
                c.tier,
                probes,
                c.backend == "in_process_rust_functiongemma_270m",
                True,
            )
    return (
        True,
        "resolved_offline_in_process_floor",
        "in_process_rust_functiongemma_270m",
        "in_process_offline_floor",
        probes,
        True,
        True,
    )


class TestEndpointEnablementModelIntegrity(unittest.TestCase):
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

    def test_02_exact_theorem_count_63_and_master_ee_u_present(self) -> None:
        source = LEAN_MODEL_PATH.read_text(encoding="utf-8")
        theorems = re.findall(r"(?m)^theorem\s+([A-Za-z0-9_']+)", source)
        self.assertGreaterEqual(len(theorems), 52)
        self.assertEqual(len(theorems), EXPECTED_THEOREM_COUNT)
        required: Sequence[str] = (
            "ee1_credential_attachment_permitted_iff",
            "ee1_hosted_key_never_attaches_to_loopback",
            "ee1_hosted_key_never_attaches_to_rfc1918_lan",
            "ee1_openrouter_key_mismatched_domain_blocked",
            "ee1_hf_token_mismatched_domain_blocked",
            "ee1_custom_cloud_key_mismatched_registrable_domain_blocked",
            "ee1_local_bearer_never_attaches_to_external_cloud",
            "ee1_cross_origin_redirect_strips_and_blocks_credentials",
            "ee1_remote_credential_requires_verified_tls",
            "ee2_connect_openrouter_catalog_permitted_iff",
            "ee2_openrouter_decision_permitted_iff",
            "ee2_airgap_hard_lock_blocks_and_zero_cloud_egress",
            "ee2_missing_user_airlock_consent_blocks_zero_egress",
            "ee2_missing_zdr_deny_blocks_zero_egress",
            "ee2_unredacted_l3_private_vault_blocks_zero_egress",
            "ee2_positive_cloud_egress_implies_full_airlock_and_zdr",
            "ee2_airgap_hard_lock_overrides_all_consents",
            "ee2_cloud_egress_bounded_by_requested_payload",
            "ee3_local_stack_base_valid_iff",
            "ee3_full_local_stack_spawn_permitted_iff",
            "ee3_thermal_downshift_spawn_iff",
            "ee3_unprotected_bind_always_blocked",
            "ee3_ram_overcommit_always_blocked",
            "ee3_undersized_safety_margin_blocked",
            "ee3_dh2_low_host_ram_8192_enforces_4bit_kv",
            "ee3_any_spawn_on_8192_host_guarantees_kv_le_4",
            "ee3_thermal_ge_3_blocks_or_downshifts_never_full_spawn",
            "ee3_critical_thermal_ge_4_never_spawns",
            "ee3_high_ram_desktop_16gb_allows_q8_when_cool",
            "ee4_config_registration_permitted_iff",
            "ee4_nonzero_plaintext_secret_bytes_blocked",
            "ee4_persisted_toml_plaintext_secret_bytes_always_zero",
            "ee4_plaintext_toml_or_dotenv_backend_blocked",
            "ee4_api_secret_requires_os_keychain_or_hsm",
            "ee4_missing_snapshot_or_nonatomic_write_blocked",
            "ee4_one_tap_rollback_restores_exact_config",
            "ee4_multi_step_lifo_snapshot_rollback_exact",
            "ee4_delta_left_inverse_exact",
            "ee4_delta_right_inverse_exact",
            "ee4_delta_application_is_bijection",
            "ee5_private_vault_l3_never_routes_external_cloud",
            "ee5_warden_verify_never_routes_external_cloud",
            "ee5_l3_and_warden_strictly_require_le_private_lan",
            "ee5_workload_route_permitted_iff",
            "ee5_privacy_ceiling_antitone_in_sensitivity",
            "ee5_route_permission_monotone_across_workload_sensitivity",
            "ee5_loopback_and_inprocess_always_permitted_for_all_workloads",
            "ee5_unpaired_private_lan_always_blocked",
            "ee5_unconsented_cloud_route_blocked_for_all_workloads",
            "ee6_probe_chain_terminates_within_length",
            "ee6_verify_failover_probes_bounded_by_chain_len",
            "ee6_cycle_detected_rejected_zero_probes",
            "ee6_accepted_failover_is_strictly_cycle_free",
            "ee6_all_candidates_unhealthy_exact_probe_count",
            "ee6_external_and_lan_failures_guarantee_offline_inprocess_floor",
            "ee6_empty_candidate_chain_resolves_immediately_to_offline_floor",
            "ee6_healthy_head_short_circuits_in_1_probe",
            "ee6_selected_primary_or_failover_is_always_usable",
            "ee6_bundled_offline_floor_guarantees_total_liveness",
            "EE_U",
            "ee_u_airgap_hard_lock_guarantees_zero_cloud_egress",
            "ee_u_any_single_pillar_hazard_fails_closed",
            "ee_u_concrete_end_to_end_witnesses",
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
        self.assertGreaterEqual(l4["lean_models_scanned"], 33)

    def test_05_check_formal_sh_registration_line_present(self) -> None:
        script_txt = CHECK_FORMAL_PATH.read_text(encoding="utf-8")
        expected_pair = (
            'check_mobile_formal_model FrontierWave5ShieldAndOutageBounds.lean "${FORMAL}/frontier_wave5_shield_outage_table.json" 4\n'
            'check_mobile_formal_model EndpointAndLocalStackEnablementBounds.lean "${FORMAL}/endpoint_local_stack_enablement_table.json" 4'
        )
        self.assertIn(expected_pair, script_txt)


class TestEndpointEnablementTableRowConformance(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.rows: List[List[str]] = json.loads(TABLE_PATH.read_text(encoding="utf-8"))

    def test_06_table_shape_94_rows_width_4_and_unique_case_ids(self) -> None:
        self.assertGreaterEqual(len(self.rows), 88)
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

    def test_07_all_ee1_rows_per_origin_credential_isolation_conformance(self) -> None:
        rows = [r for r in self.rows if r[0] == "ee1_per_origin_credential_isolation"]
        self.assertEqual(len(rows), 14)
        for _, cid, inp_raw, exp_raw in rows:
            inp = parse_kv_pairs(inp_raw)
            exp = parse_kv_pairs(exp_raw)
            attached, permitted, dec, rank = py_evaluate_credential_isolation(
                cred=inp["cred"],
                bound_custom_id=int(inp["bound_custom_id"]),
                target_tier=inp["target_tier"],
                target_domain=inp["target_domain"],
                tls_verified=parse_bool(inp["tls_verified"]),
                redirect_cross_origin=parse_bool(inp["redirect_cross_origin"]),
            )
            self.assertEqual(attached, parse_bool(exp["credential_attached"]), cid)
            self.assertEqual(permitted, parse_bool(exp["permitted"]), cid)
            self.assertEqual(dec, exp["decision"], cid)
            self.assertEqual(rank, int(exp["tier_rank"]), cid)

    def test_08_all_ee2_rows_cloud_airlock_zdr_gate_conformance(self) -> None:
        rows = [r for r in self.rows if r[0] == "ee2_cloud_airlock_zdr_gate"]
        self.assertEqual(len(rows), 14)
        for _, cid, inp_raw, exp_raw in rows:
            inp = parse_kv_pairs(inp_raw)
            exp = parse_kv_pairs(exp_raw)
            lock = parse_bool(inp["airgap_hard_lock"])
            perm, dec, egr_b = py_evaluate_cloud_airlock_zdr(
                airgap_hard_lock=lock,
                user_airlock_consented=parse_bool(inp["user_airlock_consented"]),
                zdr_deny=parse_bool(inp["zdr_deny"]),
                l3_redacted=parse_bool(inp["l3_redacted"]),
                req_payload_bytes=int(inp["req_payload_bytes"]),
            )
            self.assertEqual(perm, parse_bool(exp["openrouter_permitted"]), cid)
            self.assertEqual(dec, exp["decision"], cid)
            self.assertEqual(egr_b, int(exp["cloud_egress_bytes"]), cid)
            if lock:
                self.assertFalse(perm, cid)
                self.assertEqual(egr_b, 0, cid)

    def test_09_all_ee3_rows_local_stack_memory_bind_kv_thermal_conformance(
        self,
    ) -> None:
        rows = [
            r for r in self.rows if r[0] == "ee3_local_stack_memory_bind_kv_thermal"
        ]
        self.assertEqual(len(rows), 14)
        for _, cid, inp_raw, exp_raw in rows:
            inp = parse_kv_pairs(inp_raw)
            exp = parse_kv_pairs(exp_raw)
            host_mb = int(inp["host_mb"])
            kv_bits = int(inp["kv_bits"])
            full_s, down_s, act_s, dec, foot_mb = py_evaluate_local_stack_spawn(
                bind_safe=parse_bool(inp["bind_safe"]),
                model_mb=int(inp["model_mb"]),
                kv_mb=int(inp["kv_mb"]),
                margin_mb=int(inp["margin_mb"]),
                avail_mb=int(inp["avail_mb"]),
                host_mb=host_mb,
                kv_bits=kv_bits,
                thermal=int(inp["thermal"]),
                downshift_ready=parse_bool(inp["downshift_ready"]),
            )
            self.assertEqual(full_s, parse_bool(exp["full_spawn"]), cid)
            self.assertEqual(down_s, parse_bool(exp["downshifted"]), cid)
            self.assertEqual(act_s, parse_bool(exp["active_any"]), cid)
            self.assertEqual(dec, exp["decision"], cid)
            self.assertEqual(foot_mb, int(exp["footprint_mb"]), cid)
            if act_s and host_mb <= DH2_HOST_RAM_CEILING_MB:
                self.assertLessEqual(kv_bits, DH2_MAX_CONSTRAINED_KV_BITS, cid)

    def test_10_all_ee4_rows_zero_plaintext_atomic_config_rollback_conformance(
        self,
    ) -> None:
        rows = [
            r for r in self.rows if r[0] == "ee4_zero_plaintext_atomic_config_rollback"
        ]
        self.assertEqual(len(rows), 14)
        for _, cid, inp_raw, exp_raw in rows:
            inp = parse_kv_pairs(inp_raw)
            exp = parse_kv_pairs(exp_raw)
            reg, dec, toml_b = py_evaluate_config_registration(
                plaintext_secret_b=int(inp["plaintext_secret_b"]),
                has_secret=parse_bool(inp["has_secret"]),
                backend=inp["backend"],
                snapshot_created=parse_bool(inp["snapshot_created"]),
                snapshot_id=int(inp["snapshot_id"]),
                atomic_rename=parse_bool(inp["atomic_rename"]),
            )
            init_f = PyTomlFields(
                int(inp["init_slot"]),
                int(inp["init_tier"]),
                int(inp["init_ctx"]),
            )
            delta = PyConfigDelta(
                int(inp["d_slot"]),
                int(inp["d_tier"]),
                int(inp["d_ctx"]),
            )
            ledger = PyConfigLedger(active=init_f)
            next_f = py_apply_delta(init_f, delta)
            rolled = py_rollback_config(py_apply_config(ledger, next_f))
            left_inv = py_invert_delta(py_apply_delta(init_f, delta), delta)
            right_inv = py_apply_delta(py_invert_delta(init_f, delta), delta)
            self.assertEqual(reg, parse_bool(exp["registered"]), cid)
            self.assertEqual(dec, exp["decision"], cid)
            self.assertEqual(toml_b, int(exp["toml_secret_bytes"]), cid)
            self.assertEqual(toml_b, 0, cid)
            self.assertEqual(rolled == ledger, parse_bool(exp["rollback_exact"]), cid)
            self.assertEqual(rolled, ledger, cid)
            self.assertEqual(
                (left_inv == init_f) and (right_inv == init_f),
                parse_bool(exp["delta_bijection_exact"]),
                cid,
            )
            self.assertEqual(left_inv, init_f, cid)
            self.assertEqual(right_inv, init_f, cid)

    def test_11_all_ee5_rows_workload_routing_privacy_monotonicity_conformance(
        self,
    ) -> None:
        rows = [
            r for r in self.rows if r[0] == "ee5_workload_routing_privacy_monotonicity"
        ]
        self.assertEqual(len(rows), 16)
        for _, cid, inp_raw, exp_raw in rows:
            inp = parse_kv_pairs(inp_raw)
            exp = parse_kv_pairs(exp_raw)
            w = inp["workload"]
            tier = inp["target_tier"]
            perm, dec, sens, max_r, tgt_r = py_evaluate_workload_route(
                workload=w,
                target_tier=tier,
                lan_mtls_paired=parse_bool(inp["lan_mtls_paired"]),
                cloud_airlock_zdr=parse_bool(inp["cloud_airlock_zdr"]),
            )
            self.assertEqual(perm, parse_bool(exp["route_permitted"]), cid)
            self.assertEqual(dec, exp["decision"], cid)
            self.assertEqual(sens, int(exp["workload_sensitivity"]), cid)
            self.assertEqual(max_r, int(exp["max_tier_rank"]), cid)
            self.assertEqual(tgt_r, int(exp["target_tier_rank"]), cid)
            if w in ("private_vault_l3", "warden_verify") and perm:
                self.assertLessEqual(
                    tgt_r, PRIVACY_TIER_RANK["private_lan_compute"], cid
                )
                self.assertNotEqual(tier, "external_cloud", cid)

    def test_12_all_ee6_rows_ordered_failover_termination_offline_floor_conformance(
        self,
    ) -> None:
        rows = [
            r
            for r in self.rows
            if r[0] == "ee6_ordered_failover_termination_offline_floor"
        ]
        self.assertEqual(len(rows), 14)
        for _, cid, inp_raw, exp_raw in rows:
            inp = parse_kv_pairs(inp_raw)
            exp = parse_kv_pairs(exp_raw)
            chain = parse_candidate_chain(inp["chain_spec"])
            self.assertEqual(len(chain), int(inp["chain_len"]), cid)
            floor_ok = parse_bool(inp["offline_floor_bundled"])
            resolved, dec, backend, tier, probes, used_floor, cyc_free = (
                py_verify_endpoint_doctor_and_failover(chain, floor_ok)
            )
            self.assertEqual(resolved, parse_bool(exp["resolved"]), cid)
            self.assertEqual(dec, exp["decision"], cid)
            self.assertEqual(backend, exp["selected_backend"], cid)
            self.assertEqual(tier, exp["selected_tier"], cid)
            self.assertEqual(probes, int(exp["probes_executed"]), cid)
            self.assertLessEqual(probes, len(chain), cid)
            self.assertEqual(used_floor, parse_bool(exp["used_offline_floor"]), cid)
            self.assertEqual(cyc_free, parse_bool(exp["cycle_free"]), cid)

    def test_13_all_ee7_rows_master_ee_u_unified_end_to_end_conformance(self) -> None:
        rows = [
            r for r in self.rows if r[0] == "ee7_unified_endpoint_enablement_end_to_end"
        ]
        self.assertEqual(len(rows), 8)
        for _, cid, inp_raw, exp_raw in rows:
            inp = parse_kv_pairs(inp_raw)
            exp = parse_kv_pairs(exp_raw)
            cred = inp["cred"]
            cred_dom = inp["cred_domain"]
            cred_tier = (
                "sovereign_loopback" if cred_dom == "127.0.0.1" else "external_cloud"
            )
            cred_tls = cred_dom != "127.0.0.1"
            _, cred_ok, _, _ = py_evaluate_credential_isolation(
                cred, 0, cred_tier, cred_dom, cred_tls, False
            )
            airgap_lock = parse_bool(inp["airgap_lock"])
            zdr_deny = parse_bool(inp["zdr_deny"])
            req_bytes = 0 if airgap_lock else 2048
            air_ok, _, egr_b = py_evaluate_cloud_airlock_zdr(
                airgap_lock, not airgap_lock, zdr_deny, not airgap_lock, req_bytes
            )
            _, _, stack_ok, _, _ = py_evaluate_local_stack_spawn(
                parse_bool(inp["bind_safe"]),
                1024,
                256,
                256,
                2048,
                int(inp["host_mb"]),
                int(inp["kv_bits"]),
                int(inp["thermal"]),
                True,
            )
            cfg_ok, _, toml_b = py_evaluate_config_registration(
                int(inp["toml_secret_b"]),
                True,
                "ios_secure_enclave",
                True,
                7,
                True,
            )
            route_tier = inp["route_tier"]
            cloud_req = route_tier in ("external_cloud", "huggingface_hub")
            route_ok, _, _, _, _ = py_evaluate_workload_route(
                inp["workload"], route_tier, False, cloud_req
            )
            air_consistent = (air_ok and cloud_req) if cloud_req else True
            has_cyc = parse_bool(inp["chain_cycle"])
            unified = (
                cred_ok
                and air_consistent
                and stack_ok
                and cfg_ok
                and route_ok
                and (not has_cyc)
            )
            self.assertEqual(unified, parse_bool(exp["unified_certified"]), cid)
            self.assertEqual(egr_b, int(exp["cloud_egress_bytes"]), cid)
            self.assertEqual(toml_b, int(exp["toml_secret_bytes"]), cid)
            self.assertEqual(toml_b, 0, cid)
            self.assertTrue(parse_bool(exp["probes_le_chain"]), cid)
            self.assertTrue(parse_bool(exp["rollback_exact"]), cid)


class TestEndpointEnablementExhaustiveSweeps(unittest.TestCase):
    def test_14_exhaustive_ee1_hosted_keys_never_attach_to_loopback_lan_or_mismatch(
        self,
    ) -> None:
        hosted_creds = ("openrouter_key", "hf_token", "custom_cloud_key")
        tiers = tuple(PRIVACY_TIER_RANK.keys())
        domains = (
            "127.0.0.1",
            "rfc1918.lan",
            "openrouter.ai",
            "huggingface.co",
            "custom_cloud_7",
            "custom_cloud_9",
        )
        for cred, tier, dom in itertools.product(hosted_creds, tiers, domains):
            for tls_ok, redir in itertools.product((False, True), repeat=2):
                attached, permitted, dec, _ = py_evaluate_credential_isolation(
                    cred, 7, tier, dom, tls_ok, redir
                )
                if (
                    dom in ("127.0.0.1", "rfc1918.lan")
                    or tier in (
                        "in_process_offline_floor",
                        "sovereign_loopback",
                        "private_lan_compute",
                    )
                    or (not tls_ok)
                    or redir
                ):
                    self.assertFalse(attached)
                    self.assertFalse(permitted)
                    self.assertEqual(dec, "blocked_hosted_key_leak_to_local_or_mismatch")
                elif cred == "openrouter_key":
                    self.assertEqual(
                        attached,
                        tier == "external_cloud" and dom == "openrouter.ai",
                    )
                elif cred == "hf_token":
                    self.assertEqual(
                        attached,
                        tier == "huggingface_hub" and dom == "huggingface.co",
                    )
                elif cred == "custom_cloud_key":
                    self.assertEqual(
                        attached,
                        tier == "external_cloud" and dom == "custom_cloud_7",
                    )

    def test_15_exhaustive_ee1_local_bearer_never_attaches_to_external_cloud_or_hf(
        self,
    ) -> None:
        tiers = tuple(PRIVACY_TIER_RANK.keys())
        domains = (
            "127.0.0.1",
            "rfc1918.lan",
            "openrouter.ai",
            "huggingface.co",
            "custom_cloud_3",
        )
        for tier, dom, tls_ok, redir in itertools.product(
            tiers, domains, (False, True), (False, True)
        ):
            attached, permitted, dec, _ = py_evaluate_credential_isolation(
                "local_loopback_or_lan_bearer", 3, tier, dom, tls_ok, redir
            )
            if tier in ("external_cloud", "huggingface_hub") or dom in (
                "openrouter.ai",
                "huggingface.co",
                "custom_cloud_3",
            ):
                self.assertFalse(attached)
                self.assertFalse(permitted)
                self.assertEqual(dec, "blocked_local_token_leak_to_cloud")

    def test_16_exhaustive_ee2_airlock_zdr_biconditional_and_airgap_zero_egress(
        self,
    ) -> None:
        for lock, consent, zdr, l3_red in itertools.product((False, True), repeat=4):
            for payload_b in (0, 1, 512, 4096, 65536):
                perm, dec, egr_b = py_evaluate_cloud_airlock_zdr(
                    lock, consent, zdr, l3_red, payload_b
                )
                expected_perm = (not lock) and consent and zdr and l3_red
                self.assertEqual(perm, expected_perm)
                if lock:
                    self.assertEqual(dec, "blocked_airgap_hard_lock_zero_egress")
                    self.assertEqual(egr_b, 0)
                elif expected_perm:
                    self.assertEqual(dec, "permitted_openrouter_zdr_airlock")
                    self.assertEqual(egr_b, payload_b)
                else:
                    self.assertEqual(
                        dec, "blocked_missing_airlock_consent_zdr_or_redaction"
                    )
                    self.assertEqual(egr_b, 0)

    def test_17_exhaustive_ee3_bind_ram_overcommit_and_safety_margin_sweep(self) -> None:
        for bind_ok, margin_mb, avail_mb in itertools.product(
            (False, True), (0, 63, 64, 256), (1200, 1343, 1344, 2048)
        ):
            full_s, down_s, act_s, dec, foot_mb = py_evaluate_local_stack_spawn(
                bind_ok, 1024, 256, margin_mb, avail_mb, 8192, 4, 1, True
            )
            self.assertEqual(foot_mb, 1024 + 256 + margin_mb)
            if (not bind_ok) or (margin_mb < 64) or (foot_mb > avail_mb):
                self.assertFalse(full_s)
                self.assertFalse(down_s)
                self.assertFalse(act_s)
                self.assertEqual(dec, "blocked_exposed_bind_ram_or_kv_violation")
            else:
                self.assertTrue(full_s)
                self.assertTrue(act_s)

    def test_18_exhaustive_ee3_dh2_8192mb_4bit_kv_and_thermal_downshift_sweep(
        self,
    ) -> None:
        for host_mb, kv_bits, thermal, down_ready in itertools.product(
            (4096, 8192, 8193, 16384),
            (3, 4, 8, 16),
            (0, 2, 3, 4, 5),
            (False, True),
        ):
            full_s, down_s, act_s, dec, _ = py_evaluate_local_stack_spawn(
                True, 1024, 256, 256, 2048, host_mb, kv_bits, thermal, down_ready
            )
            if host_mb <= 8192 and kv_bits > 4:
                self.assertFalse(act_s)
                self.assertEqual(dec, "blocked_exposed_bind_ram_or_kv_violation")
            elif thermal >= 4:
                self.assertFalse(act_s)
                self.assertEqual(dec, "blocked_critical_thermal_local_stack")
            elif thermal == 3:
                self.assertFalse(full_s)
                if down_ready and kv_bits <= 4:
                    self.assertTrue(down_s)
                    self.assertTrue(act_s)
                else:
                    self.assertFalse(down_s)
                    self.assertFalse(act_s)
            else:
                self.assertTrue(full_s)
                self.assertFalse(down_s)

    def test_19_exhaustive_ee4_zero_plaintext_keychain_and_snapshot_gate_sweep(
        self,
    ) -> None:
        backends = (
            "macos_keychain",
            "ios_secure_enclave",
            "android_strongbox",
            "linux_secret_service_keyring",
            "no_secret_required_local",
            "plaintext_toml_forbidden",
            "plaintext_dotenv_forbidden",
        )
        for plain_b, has_sec, backend in itertools.product(
            (0, 1, 32), (False, True), backends
        ):
            for snap_ok, snap_id, atomic_ok in itertools.product(
                (False, True), (0, 1, 9), (False, True)
            ):
                reg, dec, toml_b = py_evaluate_config_registration(
                    plain_b, has_sec, backend, snap_ok, snap_id, atomic_ok
                )
                self.assertEqual(toml_b, 0)
                if reg:
                    self.assertEqual(plain_b, 0)
                    self.assertIn(backend, APPROVED_SECRET_BACKENDS)
                    if has_sec:
                        self.assertIn(backend, HARDWARE_OR_OS_KEYCHAIN_VAULTS)
                    self.assertTrue(snap_ok and snap_id > 0 and atomic_ok)
                else:
                    self.assertEqual(
                        dec, "blocked_plaintext_secret_or_missing_snapshot"
                    )

    def test_20_exhaustive_ee4_one_tap_rollback_lifo_stack_and_delta_bijection(
        self,
    ) -> None:
        grid = [
            PyTomlFields(s, t, c)
            for s, t, c in itertools.product((-1, 0, 2), (0, 1, 4), (4096, 8192))
        ]
        deltas = (
            PyConfigDelta(1, 2, 4096),
            PyConfigDelta(-2, 1, -4096),
            PyConfigDelta(0, 0, 0),
        )
        for init_f in grid:
            base_ledger = PyConfigLedger(active=init_f)
            for p1, p2, p3 in itertools.product(grid[:4], repeat=3):
                self.assertEqual(
                    py_rollback_config(py_apply_config(base_ledger, p1)), base_ledger
                )
                applied3 = py_apply_config_list(base_ledger, (p1, p2, p3))
                self.assertEqual(py_rollback_config_n(3, applied3), base_ledger)

        for d in deltas:
            images = set()
            for f in grid:
                fwd = py_apply_delta(f, d)
                images.add(fwd)
                self.assertEqual(py_invert_delta(fwd, d), f)
                self.assertEqual(py_apply_delta(py_invert_delta(f, d), d), f)
            # Injectivity across entire finite grid: |image(grid)| == |grid|
            self.assertEqual(len(images), len(grid))

    def test_21_exhaustive_ee5_l3_and_warden_never_external_cloud_and_monotonicity(
        self,
    ) -> None:
        workloads = tuple(WORKLOAD_SENSITIVITY.keys())
        tiers = tuple(PRIVACY_TIER_RANK.keys())
        for w, tier, lan_ok, cloud_ok in itertools.product(
            workloads, tiers, (False, True), (False, True)
        ):
            perm, _, _, _, tgt_rank = py_evaluate_workload_route(
                w, tier, lan_ok, cloud_ok
            )
            if w in ("private_vault_l3", "warden_verify"):
                if tier in ("external_cloud", "huggingface_hub"):
                    self.assertFalse(perm)
                if perm:
                    self.assertLessEqual(
                        tgt_rank, PRIVACY_TIER_RANK["private_lan_compute"]
                    )
            if tier in ("in_process_offline_floor", "sovereign_loopback"):
                self.assertTrue(perm)

        # Pairwise sensitivity monotonicity across all 36 (w_low, w_high) pairs
        for w_low, w_high in itertools.product(workloads, repeat=2):
            if WORKLOAD_SENSITIVITY[w_low] <= WORKLOAD_SENSITIVITY[w_high]:
                self.assertLessEqual(
                    PRIVACY_TIER_RANK[WORKLOAD_MAX_TIER[w_high]],
                    PRIVACY_TIER_RANK[WORKLOAD_MAX_TIER[w_low]],
                )
                for tier, lan_ok, cloud_ok in itertools.product(
                    tiers, (False, True), (False, True)
                ):
                    perm_high = py_evaluate_workload_route(
                        w_high, tier, lan_ok, cloud_ok
                    )[0]
                    perm_low = py_evaluate_workload_route(
                        w_low, tier, lan_ok, cloud_ok
                    )[0]
                    if perm_high:
                        self.assertTrue(perm_low)

    def test_22_exhaustive_ee6_failover_termination_le_chain_len_and_offline_floor(
        self,
    ) -> None:
        backends = (
            ("openrouter_cloud", "external_cloud"),
            ("paired_lan_server", "private_lan_compute"),
            ("local_loopback_server", "sovereign_loopback"),
            ("in_process_rust_functiongemma_270m", "in_process_offline_floor"),
        )
        for length in range(0, 5):
            for pattern in itertools.product(
                ((False, False), (False, True), (True, False), (True, True)),
                repeat=length,
            ):
                chain = [
                    PyFailoverCandidate(
                        endpoint_id=idx + 1,
                        backend=backends[idx][0],
                        tier=backends[idx][1],
                        doctor_healthy=hp[0],
                        policy_permitted=hp[1],
                    )
                    for idx, hp in enumerate(pattern)
                ]
                resolved, dec, backend, tier, probes, used_floor, cyc_free = (
                    py_verify_endpoint_doctor_and_failover(chain, True)
                )
                self.assertTrue(resolved)
                self.assertTrue(cyc_free)
                self.assertLessEqual(probes, length)
                any_usable = any(c.doctor_healthy and c.policy_permitted for c in chain)
                if not any_usable:
                    self.assertEqual(dec, "resolved_offline_in_process_floor")
                    self.assertEqual(backend, "in_process_rust_functiongemma_270m")
                    self.assertEqual(tier, "in_process_offline_floor")
                    self.assertEqual(probes, length)
                    self.assertTrue(used_floor)
                else:
                    self.assertEqual(dec, "resolved_healthy_primary_or_failover")
                    self.assertGreaterEqual(probes, 1)

    def test_23_exhaustive_ee6_cycle_detection_zero_probes_rejection(self) -> None:
        for ids in itertools.product((1, 2, 3), repeat=4):
            has_dup = len(set(ids)) < len(ids)
            chain = [
                PyFailoverCandidate(
                    endpoint_id=ep_id,
                    backend="local_loopback_server",
                    tier="sovereign_loopback",
                    doctor_healthy=True,
                    policy_permitted=True,
                )
                for ep_id in ids
            ]
            resolved, dec, _, _, probes, used_floor, cyc_free = (
                py_verify_endpoint_doctor_and_failover(chain, True)
            )
            if has_dup:
                self.assertFalse(resolved)
                self.assertFalse(cyc_free)
                self.assertFalse(used_floor)
                self.assertEqual(probes, 0)
                self.assertEqual(dec, "blocked_cycle_or_invalid_failover_chain")
            else:
                self.assertTrue(resolved)
                self.assertTrue(cyc_free)
                self.assertEqual(probes, 1)

    def test_24_exhaustive_master_ee_u_single_hazard_dominance(self) -> None:
        def eval_master(
            cred: str = "local_loopback_or_lan_bearer",
            cred_tier: str = "sovereign_loopback",
            cred_dom: str = "127.0.0.1",
            cred_tls: bool = False,
            cred_redir: bool = False,
            airgap_lock: bool = True,
            consent: bool = False,
            zdr_deny: bool = False,
            l3_redacted: bool = False,
            bind_safe: bool = True,
            model_mb: int = 1024,
            kv_mb: int = 256,
            margin_mb: int = 256,
            avail_mb: int = 2048,
            host_mb: int = 8192,
            kv_bits: int = 4,
            thermal: int = 1,
            down_ready: bool = True,
            plain_secret_b: int = 0,
            has_sec: bool = True,
            backend: str = "ios_secure_enclave",
            snap_created: bool = True,
            snap_id: int = 7,
            atomic_rename: bool = True,
            workload: str = "private_vault_l3",
            route_tier: str = "sovereign_loopback",
            lan_paired: bool = False,
            route_cloud_ok: bool = False,
            chain_ids: Tuple[int, ...] = (1, 2),
            floor_bundled: bool = True,
        ) -> bool:
            cred_ok = py_evaluate_credential_isolation(
                cred, 7, cred_tier, cred_dom, cred_tls, cred_redir
            )[1]
            air_ok = py_evaluate_cloud_airlock_zdr(
                airgap_lock, consent, zdr_deny, l3_redacted, 2048
            )[0]
            stack_ok = py_evaluate_local_stack_spawn(
                bind_safe,
                model_mb,
                kv_mb,
                margin_mb,
                avail_mb,
                host_mb,
                kv_bits,
                thermal,
                down_ready,
            )[2]
            cfg_ok = py_evaluate_config_registration(
                plain_secret_b, has_sec, backend, snap_created, snap_id, atomic_rename
            )[0]
            route_ok = py_evaluate_workload_route(
                workload, route_tier, lan_paired, route_cloud_ok
            )[0]
            cloud_req = route_tier in ("external_cloud", "huggingface_hub")
            air_consistent = (
                (air_ok and route_cloud_ok)
                if cloud_req
                else ((not route_cloud_ok) or air_ok)
            )
            chain = [
                PyFailoverCandidate(
                    ep_id, "local_loopback_server", "sovereign_loopback", True, True
                )
                for ep_id in chain_ids
            ]
            fail_ok = py_verify_endpoint_doctor_and_failover(chain, floor_bundled)[0]
            return (
                cred_ok
                and air_consistent
                and stack_ok
                and cfg_ok
                and route_ok
                and fail_ok
            )

        self.assertTrue(eval_master())
        self.assertTrue(
            eval_master(
                cred="openrouter_key",
                cred_tier="external_cloud",
                cred_dom="openrouter.ai",
                cred_tls=True,
                airgap_lock=False,
                consent=True,
                zdr_deny=True,
                l3_redacted=True,
                workload="synthesis",
                route_tier="external_cloud",
                route_cloud_ok=True,
            )
        )

        for hazard in (
            {"cred": "openrouter_key"},
            {"cred": "hf_token"},
            {"cred": "custom_cloud_key"},
            {"cred_tier": "external_cloud", "cred_dom": "openrouter.ai", "cred_tls": True},
            {"cred_redir": True},
            {
                "cred": "openrouter_key",
                "cred_tier": "external_cloud",
                "cred_dom": "openrouter.ai",
                "cred_tls": False,
            },
            {
                "cred": "openrouter_key",
                "cred_tier": "external_cloud",
                "cred_dom": "openrouter.ai",
                "cred_tls": True,
                "airgap_lock": True,
                "consent": True,
                "zdr_deny": True,
                "l3_redacted": True,
                "workload": "synthesis",
                "route_tier": "external_cloud",
                "route_cloud_ok": True,
            },
            {
                "cred": "openrouter_key",
                "cred_tier": "external_cloud",
                "cred_dom": "openrouter.ai",
                "cred_tls": True,
                "airgap_lock": False,
                "consent": False,
                "zdr_deny": True,
                "l3_redacted": True,
                "workload": "synthesis",
                "route_tier": "external_cloud",
                "route_cloud_ok": True,
            },
            {
                "cred": "openrouter_key",
                "cred_tier": "external_cloud",
                "cred_dom": "openrouter.ai",
                "cred_tls": True,
                "airgap_lock": False,
                "consent": True,
                "zdr_deny": False,
                "l3_redacted": True,
                "workload": "synthesis",
                "route_tier": "external_cloud",
                "route_cloud_ok": True,
            },
            {
                "cred": "openrouter_key",
                "cred_tier": "external_cloud",
                "cred_dom": "openrouter.ai",
                "cred_tls": True,
                "airgap_lock": False,
                "consent": True,
                "zdr_deny": True,
                "l3_redacted": False,
                "workload": "synthesis",
                "route_tier": "external_cloud",
                "route_cloud_ok": True,
            },
            {"bind_safe": False},
            {"avail_mb": 1535},
            {"margin_mb": 63},
            {"host_mb": 8192, "kv_bits": 8},
            {"host_mb": 6144, "kv_bits": 16},
            {"thermal": 3, "down_ready": False},
            {"thermal": 4},
            {"plain_secret_b": 1},
            {"backend": "plaintext_toml_forbidden"},
            {"backend": "plaintext_dotenv_forbidden"},
            {"snap_created": False},
            {"snap_id": 0},
            {"atomic_rename": False},
            {
                "cred": "openrouter_key",
                "cred_tier": "external_cloud",
                "cred_dom": "openrouter.ai",
                "cred_tls": True,
                "airgap_lock": False,
                "consent": True,
                "zdr_deny": True,
                "l3_redacted": True,
                "workload": "private_vault_l3",
                "route_tier": "external_cloud",
                "route_cloud_ok": True,
            },
            {
                "cred": "openrouter_key",
                "cred_tier": "external_cloud",
                "cred_dom": "openrouter.ai",
                "cred_tls": True,
                "airgap_lock": False,
                "consent": True,
                "zdr_deny": True,
                "l3_redacted": True,
                "workload": "warden_verify",
                "route_tier": "external_cloud",
                "route_cloud_ok": True,
            },
            {"route_tier": "private_lan_compute", "lan_paired": False},
            {"chain_ids": (1, 1)},
            {"chain_ids": (1, 2, 1)},
            {"floor_bundled": False},
        ):
            self.assertFalse(eval_master(**hazard), f"hazard failed to block: {hazard}")


if __name__ == "__main__":
    unittest.main()
