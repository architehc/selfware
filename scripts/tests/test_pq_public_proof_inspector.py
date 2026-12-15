#!/usr/bin/env python3
"""Unit & Lean 4 Model #29 (`PqPublicProofSoundness.lean`) conformance tests
for `scripts/pq_public_proof_inspector.py`.

100% Python 3.9+ standard-library only (bare `--without-pip` venv compatible;
ZERO network calls; ZERO third-party dependencies).
"""

from __future__ import annotations

import copy
import hashlib
import itertools
import json
import os
import pathlib
import re
import shutil
import subprocess
import sys
import unittest
from typing import Dict, List, Optional


TESTS_DIR = pathlib.Path(__file__).resolve().parent
SCRIPTS_DIR = TESTS_DIR.parent
REPO_ROOT = SCRIPTS_DIR.parent
FORMAL_DIR = REPO_ROOT / "formal"
LEAN_MODEL_PATH = FORMAL_DIR / "PqPublicProofSoundness.lean"
TABLE_PATH = FORMAL_DIR / "pq_public_proof_soundness_table.json"
DOC_PATH = REPO_ROOT / "docs" / "mobile" / "PQ_SELECTIVE_DISCLOSURE_PROOF_PROTOCOL.md"
INSPECTOR_PATH = SCRIPTS_DIR / "pq_public_proof_inspector.py"

if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import audit_privacy_preservation_redteam as privacy_rt  # noqa: E402
import pq_public_proof_inspector as pqp  # noqa: E402


EXPECTED_TABLE_ROWS = 64
EXPECTED_SECTION_COUNTS: Dict[str, int] = {
    "pqp1_zero_secret_envelope": 13,
    "pqp2_difficult_key_and_fips204_verify": 15,
    "pqp3_blinded_merkle_domain_separation": 12,
    "pqp4_offline_zero_egress_verifier": 12,
    "pqp5_honest_ground_truth_claim_binding": 12,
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


def find_lean_binaries() -> List[str]:
    found: List[str] = []
    lean_436 = (
        pathlib.Path.home()
        / ".elan"
        / "toolchains"
        / "leanprover--lean4---v4.36.0"
        / "bin"
        / "lean"
    )
    if lean_436.is_file():
        found.append(str(lean_436))
    elan_default = pathlib.Path.home() / ".elan" / "bin" / "lean"
    if elan_default.is_file() and str(elan_default) not in found:
        found.append(str(elan_default))
    which_lean = shutil.which("lean")
    if which_lean and which_lean not in found:
        found.append(which_lean)
    return found


class TestPqPublicProofFormalIntegrity(unittest.TestCase):
    def test_01_zero_proof_escapes_and_l4_comment_hygiene(self) -> None:
        self.assertTrue(LEAN_MODEL_PATH.is_file(), f"missing {LEAN_MODEL_PATH}")
        raw_source = LEAN_MODEL_PATH.read_text(encoding="utf-8")
        code_only = strip_lean_comments(raw_source)
        for forbidden in ("sorry", "admit", "axiom", "native_decide", "unsafe"):
            self.assertIsNone(
                re.search(r"\b" + forbidden + r"\b", code_only),
                f"forbidden escape '{forbidden}' found in Lean code",
            )
            self.assertIsNone(
                re.search(forbidden, raw_source, flags=re.IGNORECASE),
                f"forbidden word '{forbidden}' found in raw Lean file (L4 hygiene rule)",
            )
        self.assertIn("What is proved (0 proof escapes):", raw_source)

    def test_02_theorem_count_and_required_headline_theorems(self) -> None:
        source = LEAN_MODEL_PATH.read_text(encoding="utf-8")
        theorems = re.findall(r"(?m)^theorem\s+([A-Za-z0-9_']+)", source)
        self.assertGreaterEqual(len(theorems), 24)
        self.assertEqual(len(theorems), 31)
        required = (
            "pqp1_accept_envelope_iff",
            "pqp1_accepted_envelope_zero_secret_and_undisclosed_exposure",
            "pqp1_any_secret_or_undisclosed_leak_rejected",
            "pqp1_nonzero_exposure_bytes_iff_leak_flag",
            "pqp1_nonzero_exposure_always_rejected",
            "pqp1_mint_clean_envelope_accepted_and_zero_leak",
            "pqp2_verify_public_pq_proof_iff",
            "pqp2_wrong_fips204_key_or_sig_size_rejected",
            "pqp2_weak_difficulty_work_rejected",
            "pqp2_replay_or_expired_challenge_rejected",
            "pqp2_forged_sig_or_merkle_tamper_rejected",
            "pqp2_difficulty_monotone",
            "pqp3_leaf_ne_internal_tag",
            "pqp3_domain_separated_digests_never_collide",
            "pqp3_verify_blinded_merkle_leaf_iff",
            "pqp3_unblinded_low_salt_rejected_fail_closed",
            "pqp3_internal_as_leaf_confusion_rejected",
            "pqp3_leaf_in_internal_path_rejected",
            "pqp4_offline_verifier_allowed_iff",
            "pqp4_verifier_network_bytes_always_zero",
            "pqp4_ca_ocsp_or_cloud_always_blocked",
            "pqp4_pure_offline_airgapped_succeeds",
            "pqp5_prover_allows_claim_iff",
            "pqp5_evaluate_claim_honesty_iff",
            "pqp5_inflated_rank_refused",
            "pqp5_inflated_csi_refused",
            "pqp5_exact_ground_truth_always_allowed",
            "pqp5_selective_downward_disclosure_transitive",
            "pqp_unified_soundness_implies_all_five_pillars",
            "pqp_unified_any_pillar_violation_fails_closed",
            "pqp_concrete_end_to_end_witnesses",
        )
        for thm in required:
            self.assertIn(thm, theorems, f"missing required theorem '{thm}'")

    def test_03_live_lean_436_and_default_eval_table_parity(self) -> None:
        lean_bins = find_lean_binaries()
        if not lean_bins:
            if os.environ.get("CHECK_FORMAL_REQUIRE_LEAN") == "1":
                self.fail("lean not available while CHECK_FORMAL_REQUIRE_LEAN=1")
            self.skipTest("lean binary not installed")
        committed_text = TABLE_PATH.read_text(encoding="utf-8")
        for lean_bin in lean_bins:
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
                f"{lean_bin} failed:\nSTDOUT:\n{proc.stdout}\nSTDERR:\n{proc.stderr}",
            )
            self.assertEqual(proc.stderr.strip(), "", f"unexpected stderr from {lean_bin}: {proc.stderr}")
            lines = proc.stdout.strip().splitlines()
            self.assertEqual(len(lines), 1, f"unexpected compiler warnings from {lean_bin}: {lines}")
            generated_rows = json.loads(json.loads(lines[-1]))
            formatted = "[\n" + ",\n".join("  " + json.dumps(r) for r in generated_rows) + "\n]\n"
            self.assertEqual(formatted, committed_text, f"table mismatch under {lean_bin}")

    def test_04_layer4_privacy_redteam_static_scan_passes_with_model_29(self) -> None:
        l4 = privacy_rt.audit_layer4_lean4_privacy_theorems(REPO_ROOT)
        self.assertTrue(l4["ok"], f"L4 privacy scan failed: {l4}")
        self.assertEqual(l4["escape_hatches"], 0, f"escape hatches reported: {l4}")
        self.assertGreaterEqual(l4["lean_models_scanned"], 29)


class TestPqPublicProofTableConformance(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.rows: List[List[str]] = json.loads(TABLE_PATH.read_text(encoding="utf-8"))

    def test_05_table_shape_row_count_and_unique_case_ids(self) -> None:
        self.assertGreaterEqual(len(self.rows), 56)
        self.assertEqual(len(self.rows), EXPECTED_TABLE_ROWS)
        counts: Dict[str, int] = {}
        seen = set()
        for row in self.rows:
            self.assertEqual(len(row), 4, f"row must have width 4: {row}")
            sec, cid = row[0], row[1]
            counts[sec] = counts.get(sec, 0) + 1
            self.assertNotIn((sec, cid), seen, f"duplicate case_id {(sec, cid)}")
            seen.add((sec, cid))
        self.assertEqual(counts, EXPECTED_SECTION_COUNTS)

    def test_06_all_pqp1_zero_secret_envelope_rows(self) -> None:
        rows = [r for r in self.rows if r[0] == "pqp1_zero_secret_envelope"]
        self.assertEqual(len(rows), 13)
        for _, cid, p_raw, e_raw in rows:
            p = parse_kv_pairs(p_raw)
            exp = parse_kv_pairs(e_raw)
            ok, dec, sec_b, und_b = pqp.eval_pqp1_envelope(
                is_swpq_v1=parse_bool(p["is_swpq_v1"]),
                pk_bytes=int(p["pk_bytes"]),
                sig_bytes=int(p["sig_bytes"]),
                disclosed_claim_count=int(p["disclosed"]),
                total_claim_count=int(p["total"]),
                contains_root_secret=parse_bool(p["root_secret"]),
                contains_signing_seed=parse_bool(p["signing_seed"]),
                contains_undisclosed_plaintext=parse_bool(p["undisclosed_plain"]),
            )
            self.assertEqual(ok, parse_bool(exp["accepted"]), cid)
            self.assertEqual(dec, exp["decision"], cid)
            self.assertEqual(sec_b, int(exp["exposed_secret_bytes"]), cid)
            self.assertEqual(und_b, int(exp["exposed_undisclosed_bytes"]), cid)
            if ok:
                self.assertEqual(sec_b, 0, cid)
                self.assertEqual(und_b, 0, cid)

    def test_07_all_pqp2_difficult_key_and_fips204_rows(self) -> None:
        rows = [r for r in self.rows if r[0] == "pqp2_difficult_key_and_fips204_verify"]
        self.assertEqual(len(rows), 15)
        for _, cid, p_raw, e_raw in rows:
            p = parse_kv_pairs(p_raw)
            exp = parse_kv_pairs(e_raw)
            ok, out = pqp.eval_pqp2_public_proof(
                pk_bytes=int(p["pk_bytes"]),
                sig_bytes=int(p["sig_bytes"]),
                difficulty_rounds=int(p["difficulty_rounds"]),
                memory_kib=int(p["memory_kib"]),
                challenge_matches=parse_bool(p["challenge_matches"]),
                not_expired=parse_bool(p["not_expired"]),
                mldsa65_sig_valid=parse_bool(p["mldsa65_sig_valid"]),
                merkle_path_valid=parse_bool(p["merkle_path_valid"]),
            )
            self.assertEqual(ok, parse_bool(exp["verified"]), cid)
            self.assertEqual(out, exp["outcome"], cid)

    def test_08_all_pqp3_blinded_merkle_domain_separation_rows(self) -> None:
        rows = [r for r in self.rows if r[0] == "pqp3_blinded_merkle_domain_separation"]
        self.assertEqual(len(rows), 12)
        for _, cid, p_raw, e_raw in rows:
            p = parse_kv_pairs(p_raw)
            exp = parse_kv_pairs(e_raw)
            ok, dec = pqp.eval_pqp3_blinded_merkle(
                leaf_tag=p["leaf_tag"],
                internal_all_0x01=parse_bool(p["internal_all_0x01"]),
                salt_bits=int(p["salt_bits"]),
                path_depth=int(p["path_depth"]),
                root_matches=parse_bool(p["root_matches"]),
            )
            self.assertEqual(ok, parse_bool(exp["merkle_valid"]), cid)
            self.assertEqual(dec, exp["decision"], cid)

    def test_09_all_pqp4_offline_zero_egress_verifier_rows(self) -> None:
        rows = [r for r in self.rows if r[0] == "pqp4_offline_zero_egress_verifier"]
        self.assertEqual(len(rows), 12)
        for _, cid, p_raw, e_raw in rows:
            p = parse_kv_pairs(p_raw)
            exp = parse_kv_pairs(e_raw)
            ok, dec, net_b = pqp.eval_pqp4_offline_verifier(
                mode=p["mode"],
                req_net_bytes=int(p["req_net_bytes"]),
                ca_lookup=parse_bool(p["ca_lookup"]),
                ocsp_lookup=parse_bool(p["ocsp_lookup"]),
            )
            self.assertEqual(ok, parse_bool(exp["offline_allowed"]), cid)
            self.assertEqual(dec, exp["decision"], cid)
            self.assertEqual(net_b, int(exp["verifier_network_bytes"]), cid)
            self.assertEqual(net_b, 0, f"{cid}: non-zero verifier network egress!")

    def test_10_all_pqp5_honest_ground_truth_claim_binding_rows(self) -> None:
        rows = [r for r in self.rows if r[0] == "pqp5_honest_ground_truth_claim_binding"]
        self.assertEqual(len(rows), 12)
        for _, cid, p_raw, e_raw in rows:
            p = parse_kv_pairs(p_raw)
            exp = parse_kv_pairs(e_raw)
            cr, vr = int(p["claimed_rank"]), int(p["verified_rank"])
            cc, vc = int(p["claimed_csi"]), int(p["verified_csi"])
            ok, dec = pqp.eval_pqp5_claim_honesty(
                claimed_rank=cr,
                verified_rank=vr,
                claimed_csi=cc,
                verified_csi=vc,
            )
            self.assertEqual(ok, parse_bool(exp["prover_allows"]), cid)
            self.assertEqual(ok, pqp.prover_allows_claim(cr, vr, cc, vc), cid)
            self.assertEqual(dec, exp["decision"], cid)
            self.assertEqual(ok, cr <= vr and cc <= vc, cid)


class TestPqPublicProofInspectorEndToEnd(unittest.TestCase):
    def setUp(self) -> None:
        self.claims = {
            "singularity_rank": 6,
            "compute_sovereignty_index": 88,
            "airgap_zero_egress": True,
            "private_health_notes_count": 19,
            "private_vault_key_slot": "se-slot-hidden",
        }
        self.salts = {
            cid: hashlib.sha256(f"unit-salt:{cid}".encode("utf-8")).digest()
            for cid in self.claims
        }
        self.nonce = "swpq-unit-nonce-9001"
        self.issued_at = 1_770_000_000
        self.clean_env = pqp.mint_selective_disclosure_envelope(
            all_claims=self.claims,
            disclose_claim_ids=["singularity_rank", "airgap_zero_egress"],
            verified_rank=7,
            verified_csi=95,
            challenge_nonce=self.nonce,
            issued_at_sec=self.issued_at,
            ttl_sec=120,
            difficulty_rounds=3,
            memory_kib=65536,
            salts_by_claim=self.salts,
            tree_blinding_seed=b"unit-pad-seed-32bytes-0123456789",
            difficulty_salt=b"unit-diff-salt16",
        )

    def test_11_selective_disclosure_verifies_offline_with_zero_undisclosed_leak(self) -> None:
        report = pqp.inspect_pq_proof_envelope(
            self.clean_env,
            expected_challenge_nonce=self.nonce,
            verify_now_sec=self.issued_at + 30,
            verified_ground_truth_rank=7,
            verified_ground_truth_csi=95,
        )
        self.assertTrue(report["valid"], report)
        self.assertEqual(report["verifier_network_bytes"], 0)
        self.assertEqual(report["pqp1_envelope"]["exposed_secret_bytes"], 0)
        self.assertEqual(report["pqp1_envelope"]["exposed_undisclosed_bytes"], 0)
        self.assertEqual(
            report["disclosed_claims"],
            {"singularity_rank": 6, "airgap_zero_egress": True},
        )
        raw_wire = json.dumps(self.clean_env)
        self.assertNotIn("private_health_notes_count", raw_wire)
        self.assertNotIn("se-slot-hidden", raw_wire)

    def test_12_merkle_0x00_0x01_domain_separation_and_tamper_rejection(self) -> None:
        # 1. Tampering disclosed claim value breaks Merkle root
        tampered_val = copy.deepcopy(self.clean_env)
        tampered_val["disclosed_claims"][0]["claim_value"] = 7
        rep1 = pqp.inspect_pq_proof_envelope(
            tampered_val, expected_challenge_nonce=self.nonce, verify_now_sec=self.issued_at + 5
        )
        self.assertFalse(rep1["valid"])

        # 2. Replacing leaf_0x00 with internal_0x01 (second-preimage confusion attempt) fails closed
        bad_leaf_tag = copy.deepcopy(self.clean_env)
        bad_leaf_tag["disclosed_claims"][0]["leaf_tag"] = "internal_0x01"
        rep2 = pqp.inspect_pq_proof_envelope(
            bad_leaf_tag, expected_challenge_nonce=self.nonce, verify_now_sec=self.issued_at + 5
        )
        self.assertFalse(rep2["valid"])
        self.assertEqual(
            rep2["pqp3_blinded_merkle"]["disclosed_claim_results"][0]["decision"],
            "rejected_leaf_wrong_domain_tag",
        )

        # 3. Replacing internal_0x01 in audit path with leaf_0x00 fails closed
        bad_int_tag = copy.deepcopy(self.clean_env)
        bad_int_tag["disclosed_claims"][0]["audit_path"][0]["internal_tag"] = "leaf_0x00"
        rep3 = pqp.inspect_pq_proof_envelope(
            bad_int_tag, expected_challenge_nonce=self.nonce, verify_now_sec=self.issued_at + 5
        )
        self.assertFalse(rep3["valid"])
        self.assertEqual(
            rep3["pqp3_blinded_merkle"]["disclosed_claim_results"][0]["decision"],
            "rejected_internal_wrong_domain_tag",
        )

        # 4. Short (< 256-bit) per-leaf blinding salt fails closed at both mint & verify
        with self.assertRaises(pqp.PqProofError):
            pqp.hash_blinded_leaf("singularity_rank", 5, b"\xaa" * 31)  # 248 bits < 256
        low_salt_env = copy.deepcopy(self.clean_env)
        low_salt_env["disclosed_claims"][0]["salt_hex"] = ("bb" * 31)  # 248-bit cliff
        rep4 = pqp.inspect_pq_proof_envelope(
            low_salt_env, expected_challenge_nonce=self.nonce, verify_now_sec=self.issued_at + 5
        )
        self.assertFalse(rep4["valid"])
        self.assertEqual(
            rep4["pqp3_blinded_merkle"]["disclosed_claim_results"][0]["decision"],
            "rejected_unblinded_low_entropy_salt",
        )

    def test_13_secret_material_and_bech32m_smuggling_rejected_fail_closed(self) -> None:
        for field, expected_dec in (
            ("root_secret", "rejected_contains_root_secret"),
            ("ml_dsa_65_seed", "rejected_contains_signing_seed"),
            ("undisclosed_claims_plaintext", "rejected_contains_undisclosed_plaintext"),
        ):
            bad = copy.deepcopy(self.clean_env)
            bad[field] = "0123456789abcdef" * 4
            rep = pqp.inspect_pq_proof_envelope(
                bad, expected_challenge_nonce=self.nonce, verify_now_sec=self.issued_at + 5
            )
            self.assertFalse(rep["valid"], field)
            self.assertEqual(rep["pqp1_envelope"]["decision"], expected_dec, field)

        # Smuggling a Bech32m swpq1... recovery key inside audience text is caught & rejected
        smuggled = copy.deepcopy(self.clean_env)
        smuggled["challenge"]["audience"] = "swpq1qpzry9x8gf2tvdw0s3jn54khce6mua7lqpzry9x8"
        rep_bech = pqp.inspect_pq_proof_envelope(
            smuggled, expected_challenge_nonce=self.nonce, verify_now_sec=self.issued_at + 5
        )
        self.assertFalse(rep_bech["valid"])
        self.assertEqual(rep_bech["pqp1_envelope"]["decision"], "rejected_contains_root_secret")

    def test_14_anti_replay_nonce_ttl_and_difficult_key_cliffs(self) -> None:
        # Wrong nonce
        r_nonce = pqp.inspect_pq_proof_envelope(
            self.clean_env, expected_challenge_nonce="replayed-old-nonce", verify_now_sec=self.issued_at + 10
        )
        self.assertFalse(r_nonce["valid"])
        self.assertEqual(r_nonce["pqp2_crypto_and_replay"]["outcome"], "failed_challenge_mismatch")

        # Expired TTL cliff (issued_at + 120 passes; issued_at + 121 rejects; issued_at - 1 rejects)
        r_exact_ttl = pqp.inspect_pq_proof_envelope(
            self.clean_env, expected_challenge_nonce=self.nonce, verify_now_sec=self.issued_at + 120
        )
        self.assertTrue(r_exact_ttl["valid"])
        r_expired = pqp.inspect_pq_proof_envelope(
            self.clean_env, expected_challenge_nonce=self.nonce, verify_now_sec=self.issued_at + 121
        )
        self.assertFalse(r_expired["valid"])
        self.assertEqual(r_expired["pqp2_crypto_and_replay"]["outcome"], "failed_proof_expired")
        r_future = pqp.inspect_pq_proof_envelope(
            self.clean_env, expected_challenge_nonce=self.nonce, verify_now_sec=self.issued_at - 1
        )
        self.assertFalse(r_future["valid"])

        # Difficult-key rounds=2 and memory_kib=65535 cliffs rejected at both mint & verify
        with self.assertRaises(pqp.PqProofError):
            pqp.mint_selective_disclosure_envelope(
                all_claims=self.claims,
                disclose_claim_ids=["singularity_rank"],
                verified_rank=7,
                verified_csi=95,
                challenge_nonce=self.nonce,
                issued_at_sec=self.issued_at,
                difficulty_rounds=2,
            )
        low_mem = copy.deepcopy(self.clean_env)
        low_mem["difficulty"]["memory_kib"] = 65535
        r_mem = pqp.inspect_pq_proof_envelope(
            low_mem, expected_challenge_nonce=self.nonce, verify_now_sec=self.issued_at + 10
        )
        self.assertFalse(r_mem["valid"])
        self.assertEqual(r_mem["pqp2_crypto_and_replay"]["outcome"], "failed_insufficient_memory_kib")


    def test_15_exact_fips204_1952b_3309b_cliffs_and_offline_zero_egress(self) -> None:
        # Exact 1951 B / 1953 B PK and 3308 B / 3310 B signature cliffs
        for bad_pk_len in (1951, 1953):
            bad_pk = copy.deepcopy(self.clean_env)
            bad_pk["mldsa65_public_key_hex"] = "aa" * bad_pk_len
            bad_pk["mldsa65_pk_bytes"] = bad_pk_len
            rep = pqp.inspect_pq_proof_envelope(
                bad_pk, expected_challenge_nonce=self.nonce, verify_now_sec=self.issued_at + 10
            )
            self.assertFalse(rep["valid"])
            self.assertEqual(rep["pqp2_crypto_and_replay"]["outcome"], "failed_invalid_pk_size")

        for bad_sig_len in (3308, 3310):
            bad_sig = copy.deepcopy(self.clean_env)
            bad_sig["mldsa65_signature_hex"] = "bb" * bad_sig_len
            bad_sig["mldsa65_sig_bytes"] = bad_sig_len
            rep = pqp.inspect_pq_proof_envelope(
                bad_sig, expected_challenge_nonce=self.nonce, verify_now_sec=self.issued_at + 10
            )
            self.assertFalse(rep["valid"])
            self.assertEqual(rep["pqp2_crypto_and_replay"]["outcome"], "failed_invalid_sig_size")

        # PQP4: Zero network modules imported in pq_public_proof_inspector.py + remote/OCSP blocked
        src = INSPECTOR_PATH.read_text(encoding="utf-8")
        for net_mod in ("urllib", "http.client", "socket", "requests", "httpx"):
            self.assertIsNone(re.search(r"\bimport\s+" + re.escape(net_mod), src))
        rep_ocsp = pqp.inspect_pq_proof_envelope(
            self.clean_env,
            expected_challenge_nonce=self.nonce,
            verify_now_sec=self.issued_at + 10,
            verifier_mode="cloud_ocsp_lookup",
            requested_network_bytes=512,
            ocsp_lookup_attempted=True,
        )
        self.assertFalse(rep_ocsp["valid"])
        self.assertEqual(rep_ocsp["verifier_network_bytes"], 0)
        self.assertEqual(rep_ocsp["pqp4_offline_egress"]["decision"], "blocked_remote_transport_mode")

    def test_16_dishonest_inflated_claim_rejection_pqp5(self) -> None:
        # Prover mathematically refuses to sign inflated Singularity Rank (6 > 5)
        with self.assertRaises(pqp.PqProofError) as ctx_rank:
            pqp.mint_selective_disclosure_envelope(
                all_claims={"singularity_rank": 6, "compute_sovereignty_index": 80},
                disclose_claim_ids=["singularity_rank"],
                verified_rank=5,
                verified_csi=85,
                challenge_nonce=self.nonce,
                issued_at_sec=self.issued_at,
            )
        self.assertEqual(ctx_rank.exception.code, "refused_inflated_singularity_rank")

        # Prover mathematically refuses to sign inflated CSI (89 > 88)
        with self.assertRaises(pqp.PqProofError) as ctx_csi:
            pqp.mint_selective_disclosure_envelope(
                all_claims={"singularity_rank": 5, "compute_sovereignty_index": 89},
                disclose_claim_ids=["compute_sovereignty_index"],
                verified_rank=5,
                verified_csi=88,
                challenge_nonce=self.nonce,
                issued_at_sec=self.issued_at,
            )
        self.assertEqual(ctx_csi.exception.code, "refused_inflated_compute_sovereignty_index")

        # Verifier ground-truth honesty ceiling check also rejects inflated claims
        rep_inflated = pqp.inspect_pq_proof_envelope(
            self.clean_env,  # discloses singularity_rank=6
            expected_challenge_nonce=self.nonce,
            verify_now_sec=self.issued_at + 10,
            verified_ground_truth_rank=5,
            verified_ground_truth_csi=95,
        )
        self.assertFalse(rep_inflated["valid"])
        self.assertEqual(
            rep_inflated["pqp5_claim_honesty"]["decision"],
            "refused_inflated_singularity_rank",
        )

        # Exhaustive PQP5 grid sweep: ranks 0..8 x CSI (0, 50, 80, 81, 100)
        for cr, vr in itertools.product(range(0, 9), range(0, 9)):
            for cc, vc in itertools.product((0, 50, 80, 81, 100), repeat=2):
                self.assertEqual(pqp.prover_allows_claim(cr, vr, cc, vc), cr <= vr and cc <= vc)

    def test_17_compact_qr_chunk_estimator_and_protocol_doc(self) -> None:
        self.assertTrue(DOC_PATH.is_file(), f"missing protocol doc {DOC_PATH}")
        doc_text = DOC_PATH.read_text(encoding="utf-8")
        for expected_snippet in ("swpq-proof-v1", "1,952 B", "3,309 B", "PQP1", "PQP2", "PQP3", "PQP4", "PQP5"):
            self.assertIn(expected_snippet, doc_text)

        qr = pqp.estimate_qr_chunks(self.clean_env, max_chars_per_qr_frame=1200, fps=6)
        self.assertEqual(qr["qr_protocol"], "swpq-qr-v1")
        self.assertGreater(qr["raw_json_bytes"], qr["compact_binary_bytes"])
        self.assertGreaterEqual(qr["compact_binary_bytes"], 1952 + 3309 + 32)
        self.assertEqual(len(qr["frames"]), qr["frame_count"])
        for idx, frame in enumerate(qr["frames"], start=1):
            self.assertTrue(frame.startswith(f"swpq-qr-v1:{idx:02d}/{qr['frame_count']:02d}:"))
            self.assertLessEqual(len(frame), 1200)

    def test_18_cli_self_test_json_subprocess(self) -> None:
        proc = subprocess.run(
            [sys.executable, str(INSPECTOR_PATH), "--self-test", "--json"],
            capture_output=True,
            text=True,
            timeout=30,
            check=False,
        )
        self.assertEqual(proc.returncode, 0, proc.stderr)
        payload = json.loads(proc.stdout)
        self.assertTrue(payload["ok"])
        self.assertEqual(payload["pk_bytes"], 1952)
        self.assertEqual(payload["sig_bytes"], 3309)
        self.assertEqual(payload["verifier_network_bytes"], 0)
        self.assertEqual(payload["lean_conformance_table_rows"], EXPECTED_TABLE_ROWS)


if __name__ == "__main__":
    unittest.main(verbosity=2)
