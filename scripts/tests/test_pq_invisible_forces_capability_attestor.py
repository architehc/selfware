#!/usr/bin/env python3
"""Unit tests for `scripts/pq_invisible_forces_capability_attestor.py`.

100% Python 3.9+ stdlib-only (`python3 -m venv --without-pip` compatible;
ZERO third-party dependencies; ZERO outbound network calls).

Covers:
  - 8 verifiable physical-world & productivity mastery claims (`0 B` cloud egress)
  - Selective disclosure of subsets (e.g. 2-of-8, 1-of-8, 8-of-8 + `Lv.1..Lv.7` & `CSI` tier)
  - `0x00`/`0x01`/`0x02` domain-separated 256-bit salted Merkle tree & `SWPQP1` wire codec
  - Direct `pq_public_proof_inspector.py` (`PQP1`–`PQP5`) interoperability
  - 1-bit flip tamper rejection across `salt`, `sibling`, `merkle_root`, `challenge`, `signature`, and wire bytes
  - Zero undisclosed-claim & zero raw-sensor canary leakage across JSON and binary wire frames
  - Fail-closed raw-sensor / PII scrubber across GPS, OCR, transcripts, PCM/IQ arrays, MAC/BSSID, and private habit notes
  - `AGENTS.md` Rule 3 Honest Prover Gate & `Lv.1..Lv.7` Self-Singularity breach-cap invariants
"""

from __future__ import annotations

import ast
import base64
import copy
import hashlib
import json
import math
import pathlib
import subprocess
import sys
import unittest
from typing import Any, Dict

TESTS_DIR = pathlib.Path(__file__).resolve().parent
SCRIPTS_DIR = TESTS_DIR.parent
ATTESTOR_PATH = SCRIPTS_DIR / "pq_invisible_forces_capability_attestor.py"

if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import pq_invisible_forces_capability_attestor as att  # noqa: E402
import pq_public_proof_inspector as pqp  # noqa: E402
import singularity_onboarding_engine as soe  # noqa: E402


def flip_hex_bit(hex_str: str, byte_index: int = 0, bit_mask: int = 0x01) -> str:
    """Flip exact bit(s) in a lowercase hex string at `byte_index`."""
    buf = bytearray(bytes.fromhex(hex_str))
    buf[byte_index % len(buf)] ^= bit_mask
    return bytes(buf).hex()


class TestPqInvisibleForcesCapabilityAttestor(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.ground_truth = att.earn_verified_invisible_forces_capabilities()
        cls.nonce = "swpq-unit-challenge-2026-invisible-forces-01"
        cls.issued_at = 1_765_800_000
        cls.det_salts: Dict[str, bytes] = {
            cid: hashlib.sha256(f"unit-salt:{cid}".encode("utf-8")).digest()
            for cid in cls.ground_truth.public_claims
        }
        cls.pad_seed = hashlib.sha256(b"unit-pad-seed-v1").digest()
        cls.diff_salt = b"unit-diff-salt16"

    def _mint_two_of_eight(self) -> Dict[str, Any]:
        return att.mint_invisible_forces_selective_disclosure_proof(
            ground_truth=self.ground_truth,
            disclose_claim_ids=[
                att.CAP_RX_ONLY_RF_SPECTRUM_GUARDIAN,
                att.CAP_NYQUIST_ACOUSTIC_FFT_DIAGNOSTICIAN,
            ],
            challenge_nonce=self.nonce,
            issued_at_sec=self.issued_at,
            ttl_sec=120,
            salts_by_claim=self.det_salts,
            pad_seed=self.pad_seed,
            difficulty_salt=self.diff_salt,
        )

    def test_01_all_8_capabilities_earned_strictly_locally_with_zero_egress(self) -> None:
        gt = self.ground_truth
        self.assertEqual(len(att.CANONICAL_CAPABILITY_CLAIMS_8), 8)
        for cap_id in att.CANONICAL_CAPABILITY_CLAIMS_8:
            self.assertTrue(gt.earned_capabilities[cap_id], f"expected {cap_id} earned")
            self.assertTrue(str(gt.public_claims[cap_id]).startswith("verified:"))
        self.assertEqual(gt.ambient_egress_bytes, 0)
        self.assertEqual(gt.verified_rank, 7)
        self.assertEqual(gt.verified_level_code, "Lv.7")
        self.assertEqual(gt.verified_csi, 100)
        self.assertEqual(gt.verified_csi_tier, "tier_4_defining_singularity")
        self.assertFalse(gt.honest_breach_cap_active)
        pack = att.build_compact_60law_physics_pack()
        self.assertEqual(pack["law_count"], 60)
        self.assertEqual(pack["domain_count"], 6)
        self.assertEqual(pack["pack_sha256"], gt.physics_pack_sha256)

    def test_02_selective_disclosure_2_of_8_claims_with_singularity_level_and_csi_tier(self) -> None:
        bundle = self._mint_two_of_eight()
        self.assertEqual(bundle["disclosed_capability_count"], 2)
        self.assertEqual(bundle["undisclosed_capability_count"], 6)
        self.assertEqual(bundle["raw_sensor_bytes_in_proof"], 0)
        self.assertEqual(bundle["cloud_egress_bytes"], 0)

        ver = att.verify_invisible_forces_selective_disclosure_proof(
            bundle,
            expected_challenge_nonce=self.nonce,
            verify_now_sec=self.issued_at + 15,
            verified_ground_truth_rank=7,
            verified_ground_truth_csi=100,
        )
        self.assertTrue(ver["valid"], ver)
        self.assertEqual(ver["verifier_network_bytes"], 0)
        self.assertTrue(ver["raw_sensor_pii_clean"])
        expected_keys = {
            "singularity_rank",
            "singularity_level",
            "compute_sovereignty_index",
            "csi_tier",
            att.CAP_RX_ONLY_RF_SPECTRUM_GUARDIAN,
            att.CAP_NYQUIST_ACOUSTIC_FFT_DIAGNOSTICIAN,
        }
        self.assertEqual(set(ver["disclosed_claims"].keys()), expected_keys)
        self.assertEqual(ver["disclosed_claims"]["singularity_level"], "Lv.7")
        self.assertEqual(ver["disclosed_claims"]["csi_tier"], "tier_4_defining_singularity")

    def test_03_selective_disclosure_1_of_8_and_all_8_of_8_subsets(self) -> None:
        one_bundle = att.mint_invisible_forces_selective_disclosure_proof(
            ground_truth=self.ground_truth,
            disclose_claim_ids=[att.CAP_COMPACT_60LAW_PHYSICS_POCKET_SAGE],
            challenge_nonce=self.nonce,
            issued_at_sec=self.issued_at,
            include_progression_claims=False,
        )
        self.assertEqual(one_bundle["swpqp1_proof"]["disclosed_claim_count"], 1)
        one_ver = att.verify_invisible_forces_selective_disclosure_proof(
            one_bundle,
            expected_challenge_nonce=self.nonce,
            verify_now_sec=self.issued_at + 5,
        )
        self.assertTrue(one_ver["valid"], one_ver)
        self.assertEqual(list(one_ver["disclosed_claims"].keys()), [att.CAP_COMPACT_60LAW_PHYSICS_POCKET_SAGE])

        all_bundle = att.mint_invisible_forces_selective_disclosure_proof(
            ground_truth=self.ground_truth,
            disclose_claim_ids=list(att.CANONICAL_CAPABILITY_CLAIMS_8),
            challenge_nonce=self.nonce,
            issued_at_sec=self.issued_at,
            include_progression_claims=True,
        )
        self.assertEqual(all_bundle["disclosed_capability_count"], 8)
        self.assertEqual(all_bundle["undisclosed_capability_count"], 0)
        all_ver = att.verify_invisible_forces_selective_disclosure_proof(
            all_bundle,
            expected_challenge_nonce=self.nonce,
            verify_now_sec=self.issued_at + 5,
        )
        self.assertTrue(all_ver["valid"], all_ver)
        self.assertEqual(len(all_ver["disclosed_claims"]), 12)

    def test_04_zero_undisclosed_claim_and_zero_raw_sensor_canary_leakage_in_json_and_wire(self) -> None:
        canary_workload = att.default_local_sensor_and_coach_workload()
        canary_workload["ocr_text"] = (
            "CANARY_OCR_LEASE_99421: Plan automatically renews unless cancelled 30 days prior; "
            "binding arbitration applies; cancel only by certified mail."
        )
        canary_workload["coach_utterance"] = "pls remnid me tmrw 9am CANARY_PRIVATE_HABIT_88310 in nyc"
        canary_workload["ble_advertisements"] = [
            {"name": "CANARY_BLE_TAG_771", "service_uuids": ["181a"], "rssi_dbm": -75}
        ]
        canary_workload["wifi_networks"] = [{"ssid": "CANARY_HOME_SSID_552", "security": "wpa3"}]

        gt = att.earn_verified_invisible_forces_capabilities(canary_workload)
        disclosed_two = [
            att.CAP_RX_ONLY_RF_SPECTRUM_GUARDIAN,
            att.CAP_FORGIVING_HABIT_COACH_SOVEREIGN,
        ]
        bundle = att.mint_invisible_forces_selective_disclosure_proof(
            ground_truth=gt,
            disclose_claim_ids=disclosed_two,
            challenge_nonce=self.nonce,
            issued_at_sec=self.issued_at,
        )
        serialized_json = json.dumps(bundle, sort_keys=True)
        wire_bytes = att._decode_b64u(bundle["swpqp1_wire_b64u"])
        wire_latin1 = wire_bytes.decode("latin1")

        # Undisclosed 6 capability IDs, their verified token strings, and their salts NEVER appear
        for cap_id in att.CANONICAL_CAPABILITY_CLAIMS_8:
            if cap_id in disclosed_two:
                continue
            self.assertNotIn(cap_id, serialized_json)
            self.assertNotIn(att.CAPABILITY_VERIFIED_TOKENS[cap_id], serialized_json)
            self.assertNotIn(cap_id, wire_latin1)
            self.assertNotIn(att.CAPABILITY_VERIFIED_TOKENS[cap_id], wire_latin1)

        # Raw sensor / OCR / BLE / Wi-Fi / private habit canaries NEVER appear in JSON or binary wire
        for canary in (
            "CANARY_OCR_LEASE_99421",
            "CANARY_PRIVATE_HABIT_88310",
            "CANARY_BLE_TAG_771",
            "CANARY_HOME_SSID_552",
            "162.55",
            "192.168.10.12",
            "UNTRUSTED_VISION_OCR",
            "UNTRUSTED_SENSOR_PAYLOAD",
        ):
            self.assertNotIn(canary, serialized_json)
            self.assertNotIn(canary, wire_latin1)

    def test_05_direct_pq_public_proof_inspector_interoperability_and_qr_chunks(self) -> None:
        bundle = self._mint_two_of_eight()
        insp_report = pqp.inspect_pq_proof_envelope(
            bundle["inspector_envelope"],
            expected_challenge_nonce=self.nonce,
            verify_now_sec=self.issued_at + 20,
            verified_ground_truth_rank=7,
            verified_ground_truth_csi=100,
        )
        self.assertTrue(insp_report["valid"], insp_report)
        self.assertTrue(insp_report["pqp1_envelope"]["ok"])
        self.assertTrue(insp_report["pqp2_crypto_and_replay"]["ok"])
        self.assertTrue(insp_report["pqp3_blinded_merkle"]["ok"])
        self.assertTrue(insp_report["pqp4_offline_egress"]["ok"])
        self.assertTrue(insp_report["pqp5_claim_honesty"]["ok"])
        self.assertEqual(insp_report["verifier_network_bytes"], 0)

        qr = pqp.estimate_qr_chunks(bundle["inspector_envelope"], max_chars_per_qr_frame=1200, fps=6)
        self.assertGreaterEqual(qr["frame_count"], 2)
        self.assertTrue(qr["frames"][0].startswith("swpq-qr-v1:"))

    def test_06_swpqp1_compact_wire_binary_roundtrip_and_swpqvk1_bech32m_fingerprint(self) -> None:
        bundle = self._mint_two_of_eight()
        wire_raw = att._decode_b64u(bundle["swpqp1_wire_b64u"])
        self.assertEqual(wire_raw[:6], b"SWPQP1")
        self.assertEqual(len(wire_raw), bundle["swpqp1_wire_bytes_len"])

        unpacked = att.unpack_swpqp1_wire_bytes(wire_raw)
        self.assertEqual(unpacked["protocol"], "selfware:swpq-proof-v1")
        self.assertTrue(unpacked["verifying_key_fingerprint_bech32m"].startswith("swpqvk1"))
        self.assertEqual(
            unpacked["verifying_key_fingerprint_bech32m"],
            bundle["swpqp1_proof"]["verifying_key_fingerprint_bech32m"],
        )
        self.assertEqual(unpacked["disclosed_leaves"], bundle["swpqp1_proof"]["disclosed_leaves"])

        with self.assertRaises(att.AttestationError):
            att.unpack_swpqp1_wire_bytes(wire_raw + b"\x00")
        with self.assertRaises(att.AttestationError):
            att.unpack_swpqp1_wire_bytes(b"BADMAG" + wire_raw[6:])

    def test_07_tamper_1bit_flip_in_leaf_salt_rejected_fail_closed(self) -> None:
        tampered = copy.deepcopy(self._mint_two_of_eight())
        leaf0 = tampered["swpqp1_proof"]["disclosed_leaves"][0]
        leaf0["blinding_salt_hex"] = flip_hex_bit(leaf0["blinding_salt_hex"], byte_index=7, bit_mask=0x01)
        res = att.verify_invisible_forces_selective_disclosure_proof(
            tampered,
            expected_challenge_nonce=self.nonce,
            verify_now_sec=self.issued_at + 10,
        )
        self.assertFalse(res["valid"])
        self.assertIn(res["decision"], ("rejected_leaf_digest_mismatch", "rejected_merkle_root_mismatch"))

        # Even if attacker also blanks declared leaf_sha256, root recomputation fails closed
        leaf0["leaf_sha256"] = ""
        res2 = att.verify_invisible_forces_selective_disclosure_proof(
            tampered,
            expected_challenge_nonce=self.nonce,
            verify_now_sec=self.issued_at + 10,
        )
        self.assertFalse(res2["valid"])
        self.assertEqual(res2["decision"], "rejected_merkle_root_mismatch")

    def test_08_tamper_1bit_flip_in_merkle_sibling_hash_rejected_fail_closed(self) -> None:
        tampered = copy.deepcopy(self._mint_two_of_eight())
        sibs = tampered["swpqp1_proof"]["disclosed_leaves"][1]["sibling_hashes"]
        sibs[0] = flip_hex_bit(sibs[0], byte_index=19, bit_mask=0x04)
        res = att.verify_invisible_forces_selective_disclosure_proof(
            tampered,
            expected_challenge_nonce=self.nonce,
            verify_now_sec=self.issued_at + 10,
        )
        self.assertFalse(res["valid"])
        self.assertEqual(res["decision"], "rejected_merkle_root_mismatch")

    def test_09_tamper_1bit_flip_in_merkle_root_rejected_fail_closed(self) -> None:
        tampered = copy.deepcopy(self._mint_two_of_eight())
        sw = tampered["swpqp1_proof"]
        sw["merkle_root_hex"] = flip_hex_bit(sw["merkle_root_hex"], byte_index=31, bit_mask=0x80)
        res = att.verify_invisible_forces_selective_disclosure_proof(
            tampered,
            expected_challenge_nonce=self.nonce,
            verify_now_sec=self.issued_at + 10,
        )
        self.assertFalse(res["valid"])
        self.assertEqual(res["decision"], "rejected_0x02_challenge_binding_mismatch")

    def test_10_tamper_1bit_flip_in_challenge_nonce_and_0x02_binding_rejected_fail_closed(self) -> None:
        bundle = self._mint_two_of_eight()
        # Wrong verifier challenge nonce (anti-replay)
        replay_res = att.verify_invisible_forces_selective_disclosure_proof(
            bundle,
            expected_challenge_nonce="swpq-unit-challenge-2026-DIFFERENT-SESSION",
            verify_now_sec=self.issued_at + 10,
        )
        self.assertFalse(replay_res["valid"])
        self.assertEqual(replay_res["decision"], "rejected_challenge_nonce_mismatch")

        # 1-bit flip inside proof challenge_nonce_hex
        tampered_nonce = copy.deepcopy(bundle)
        tampered_nonce["swpqp1_proof"]["challenge_nonce_hex"] = flip_hex_bit(
            tampered_nonce["swpqp1_proof"]["challenge_nonce_hex"], byte_index=0, bit_mask=0x01
        )
        res_nonce = att.verify_invisible_forces_selective_disclosure_proof(
            tampered_nonce,
            expected_challenge_nonce=self.nonce,
            verify_now_sec=self.issued_at + 10,
        )
        self.assertFalse(res_nonce["valid"])
        self.assertEqual(res_nonce["decision"], "rejected_challenge_nonce_mismatch")

        # 1-bit flip inside 0x02 challenge_binding_0x02_sha256
        tampered_bind = copy.deepcopy(bundle)
        tampered_bind["swpqp1_proof"]["challenge_binding_0x02_sha256"] = flip_hex_bit(
            tampered_bind["swpqp1_proof"]["challenge_binding_0x02_sha256"], byte_index=5, bit_mask=0x10
        )
        res_bind = att.verify_invisible_forces_selective_disclosure_proof(
            tampered_bind,
            expected_challenge_nonce=self.nonce,
            verify_now_sec=self.issued_at + 10,
        )
        self.assertFalse(res_bind["valid"])
        self.assertEqual(res_bind["decision"], "rejected_0x02_challenge_binding_mismatch")

    def test_11_tamper_1bit_flip_in_mldsa65_signature_and_wire_frame_rejected_fail_closed(self) -> None:
        tampered_sig = copy.deepcopy(self._mint_two_of_eight())
        tampered_sig["swpqp1_proof"]["signature_hex"] = flip_hex_bit(
            tampered_sig["swpqp1_proof"]["signature_hex"], byte_index=1024, bit_mask=0x02
        )
        res_sig = att.verify_invisible_forces_selective_disclosure_proof(
            tampered_sig,
            expected_challenge_nonce=self.nonce,
            verify_now_sec=self.issued_at + 10,
        )
        self.assertFalse(res_sig["valid"])
        self.assertEqual(res_sig["decision"], "rejected_invalid_mldsa65_signature")

        # 1-bit flip strictly inside compact SWPQP1 wire bytes
        tampered_wire = copy.deepcopy(self._mint_two_of_eight())
        raw_wire = bytearray(att._decode_b64u(tampered_wire["swpqp1_wire_b64u"]))
        raw_wire[2200] ^= 0x01
        tampered_wire["swpqp1_wire_b64u"] = base64.urlsafe_b64encode(bytes(raw_wire)).decode("ascii").rstrip("=")
        res_wire = att.verify_invisible_forces_selective_disclosure_proof(
            tampered_wire,
            expected_challenge_nonce=self.nonce,
            verify_now_sec=self.issued_at + 10,
        )
        self.assertFalse(res_wire["valid"])
        self.assertEqual(res_wire["decision"], "rejected_wire_json_desync")

    def test_12_domain_separation_0x00_0x01_0x02_never_collide_and_wrong_tag_rejected(self) -> None:
        salt = b"\x42" * 32
        leaf_d = att.compute_swpqp1_leaf_hash(salt, att.CAP_RX_ONLY_RF_SPECTRUM_GUARDIAN, "verified:v1")
        int_d = att.compute_swpqp1_internal_hash(salt, salt)
        pad_d = att.compute_swpqp1_padding_hash(0, salt)
        self.assertNotEqual(leaf_d, int_d)
        self.assertNotEqual(leaf_d, pad_d)
        self.assertNotEqual(int_d, pad_d)

        tampered = copy.deepcopy(self._mint_two_of_eight())
        tampered["swpqp1_proof"]["disclosed_leaves"][0]["leaf_domain_tag"] = "0x01"
        res = att.verify_invisible_forces_selective_disclosure_proof(
            tampered,
            expected_challenge_nonce=self.nonce,
            verify_now_sec=self.issued_at + 10,
        )
        self.assertFalse(res["valid"])
        self.assertEqual(res["decision"], "rejected_leaf_wrong_domain_tag")

    def test_13_fail_closed_scrubber_rejects_gps_coordinates_nmea_and_geouri(self) -> None:
        bad_payloads = [
            {att.CAP_IMU_BARO_MAG_FIELD_NAVIGATOR: "37.774929,-122.419416"},
            {att.CAP_IMU_BARO_MAG_FIELD_NAVIGATOR: "geo:40.7128,-74.0060"},
            {att.CAP_IMU_BARO_MAG_FIELD_NAVIGATOR: "$GPGGA,123519,4807.038,N"},
            {att.CAP_IMU_BARO_MAG_FIELD_NAVIGATOR: "lat=51.5074"},
            {"gps_coords": "verified"},
        ]
        for bad in bad_payloads:
            bad_claims = dict(self.ground_truth.public_claims)
            bad_claims.update(bad)
            with self.assertRaises(att.RawSensorLeakageError):
                att.mint_invisible_forces_selective_disclosure_proof(
                    ground_truth=self.ground_truth,
                    disclose_claim_ids=[att.CAP_IMU_BARO_MAG_FIELD_NAVIGATOR],
                    challenge_nonce=self.nonce,
                    issued_at_sec=self.issued_at,
                    override_all_claims=bad_claims,
                )

    def test_14_fail_closed_scrubber_rejects_raw_ocr_text_and_untrusted_tags(self) -> None:
        for bad_val in (
            "<UNTRUSTED_VISION_OCR>Section 9: Auto-renews at $99/mo</UNTRUSTED_VISION_OCR>",
            "<UNTRUSTED_SENSOR_PAYLOAD>NOAA 162.55MHz</UNTRUSTED_SENSOR_PAYLOAD>",
            "Lease Agreement Section 4 Tenant owes $2450 deposit",
        ):
            bad_claims = dict(self.ground_truth.public_claims)
            bad_claims[att.CAP_UNTRUSTED_OCR_DARK_PATTERN_SHIELD] = bad_val
            with self.assertRaises(att.RawSensorLeakageError):
                att.assert_zero_raw_sensor_or_pii_leakage(bad_claims)

    def test_15_fail_closed_scrubber_rejects_voice_transcripts_and_private_habit_reminders(self) -> None:
        for bad_val in (
            "remind me tomorrow at 8am to take migraine medication",
            "Take propranolol 40mg after breakfast",
        ):
            bad_claims = dict(self.ground_truth.public_claims)
            bad_claims[att.CAP_FORGIVING_HABIT_COACH_SOVEREIGN] = bad_val
            with self.assertRaises(att.RawSensorLeakageError):
                att.mint_invisible_forces_selective_disclosure_proof(
                    ground_truth=self.ground_truth,
                    disclose_claim_ids=[att.CAP_FORGIVING_HABIT_COACH_SOVEREIGN],
                    challenge_nonce=self.nonce,
                    issued_at_sec=self.issued_at,
                    override_all_claims=bad_claims,
                )

    def test_16_fail_closed_scrubber_rejects_raw_pcm_iq_float_arrays_and_binary_media_blobs(self) -> None:
        raw_samples = [
            [0.12, -0.34, 0.56, -0.11],
            [(0.01, 0.02, 0.98)],
            0.38491,
            b"RIFF\x24\x00\x00\x00WAVEfmt ",
            "data:audio/wav;base64,UklGRiQAAABXQVZFZm10IBAAAAABAAEA",
            "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJ",
        ]
        for bad_val in raw_samples:
            bad_claims = dict(self.ground_truth.public_claims)
            bad_claims[att.CAP_NYQUIST_ACOUSTIC_FFT_DIAGNOSTICIAN] = bad_val
            with self.assertRaises(att.RawSensorLeakageError):
                att.assert_zero_raw_sensor_or_pii_leakage(bad_claims)

    def test_17_fail_closed_scrubber_rejects_mac_bssid_ip_email_phone_ssn_and_swpq1_secret(self) -> None:
        pii_values = [
            "AA:BB:CC:11:22:33",
            "192.168.1.42",
            "alice@example.org",
            "+1-415-555-0199",
            "123-45-6789",
            "swpq1qpzry9x8gf2tvdw0s3jn54khce6mua7l",
        ]
        for pii in pii_values:
            bad_claims = dict(self.ground_truth.public_claims)
            bad_claims[att.CAP_RX_ONLY_RF_SPECTRUM_GUARDIAN] = pii
            with self.assertRaises(att.RawSensorLeakageError):
                att.assert_zero_raw_sensor_or_pii_leakage(bad_claims)

    def test_18_verifier_rejects_smuggled_pii_inside_tampered_proof_envelope(self) -> None:
        tampered = copy.deepcopy(self._mint_two_of_eight())
        tampered["swpqp1_proof"]["disclosed_leaves"][0]["claim_val"] = "37.7749,-122.4194"
        res = att.verify_invisible_forces_selective_disclosure_proof(
            tampered,
            expected_challenge_nonce=self.nonce,
            verify_now_sec=self.issued_at + 10,
        )
        self.assertFalse(res["valid"])
        self.assertFalse(res["raw_sensor_pii_clean"])
        self.assertEqual(res["decision"], "rejected_raw_sensor_or_pii_leakage")

    def test_19_honest_prover_gate_refuses_unverified_capability_claim(self) -> None:
        partial_gt = att.earn_verified_invisible_forces_capabilities(
            enable_capabilities={att.CAP_RX_ONLY_RF_SPECTRUM_GUARDIAN: False}
        )
        self.assertFalse(partial_gt.earned_capabilities[att.CAP_RX_ONLY_RF_SPECTRUM_GUARDIAN])
        self.assertEqual(partial_gt.public_claims[att.CAP_RX_ONLY_RF_SPECTRUM_GUARDIAN], "unverified")

        dishonest_claims = dict(partial_gt.public_claims)
        dishonest_claims[att.CAP_RX_ONLY_RF_SPECTRUM_GUARDIAN] = "verified:forged_rf_guardian"
        with self.assertRaises(att.AttestationError) as ctx:
            att.mint_invisible_forces_selective_disclosure_proof(
                ground_truth=partial_gt,
                disclose_claim_ids=[att.CAP_RX_ONLY_RF_SPECTRUM_GUARDIAN],
                challenge_nonce=self.nonce,
                issued_at_sec=self.issued_at,
                override_all_claims=dishonest_claims,
            )
        self.assertEqual(ctx.exception.code, "refused_unverified_capability_claim")

    def test_20_honest_prover_gate_refuses_inflated_singularity_level_or_csi(self) -> None:
        lv4_state = soe.SingularityStateInput(
            privacy_flags={"airgap_zero_egress": True, "tracker_detox_app": True, "pq_human_key_sealed": True, "sensor_taint_airlock": True},
            capability_flags={"first_voice_app_sculpted": True, "fresh_style_personalized": True, "hardware_sensor_lab_used": True},
        )
        gt_lv4 = att.earn_verified_invisible_forces_capabilities(singularity_state=lv4_state)
        self.assertEqual(gt_lv4.verified_rank, 4)
        self.assertEqual(gt_lv4.verified_level_code, "Lv.4")

        inflated = dict(gt_lv4.public_claims)
        inflated["singularity_rank"] = 7
        inflated["singularity_level"] = "Lv.7"
        with self.assertRaises(att.AttestationError) as ctx_rank:
            att.mint_invisible_forces_selective_disclosure_proof(
                ground_truth=gt_lv4,
                disclose_claim_ids=[att.CAP_RX_ONLY_RF_SPECTRUM_GUARDIAN],
                challenge_nonce=self.nonce,
                issued_at_sec=self.issued_at,
                override_all_claims=inflated,
            )
        self.assertEqual(ctx_rank.exception.code, "refused_inflated_singularity_rank")

        inflated_csi = dict(gt_lv4.public_claims)
        inflated_csi["compute_sovereignty_index"] = min(100, gt_lv4.verified_csi + 15)
        with self.assertRaises(att.AttestationError) as ctx_csi:
            att.mint_invisible_forces_selective_disclosure_proof(
                ground_truth=gt_lv4,
                disclose_claim_ids=[att.CAP_RX_ONLY_RF_SPECTRUM_GUARDIAN],
                challenge_nonce=self.nonce,
                issued_at_sec=self.issued_at,
                override_all_claims=inflated_csi,
            )
        self.assertEqual(ctx_csi.exception.code, "refused_inflated_compute_sovereignty_index")

    def test_21_singularity_lv1_to_lv7_progression_and_lv3_honest_breach_cap_on_egress(self) -> None:
        leaky_workload = att.default_local_sensor_and_coach_workload()
        leaky_workload["ambient_egress_bytes"] = 64
        leaky_gt = att.earn_verified_invisible_forces_capabilities(leaky_workload)
        self.assertTrue(leaky_gt.honest_breach_cap_active)
        self.assertLessEqual(leaky_gt.verified_rank, soe.HONEST_BREACH_MAX_RANK)
        self.assertLessEqual(leaky_gt.verified_csi, soe.HONEST_BREACH_PRIVACY_CAP)
        self.assertFalse(leaky_gt.earned_capabilities[att.CAP_ZERO_EGRESS_MULTISENSOR_FUSION])

    def test_22_cli_self_test_and_zero_network_module_imports(self) -> None:
        source = ATTESTOR_PATH.read_text(encoding="utf-8")
        tree = ast.parse(source)
        forbidden_net_modules = {"socket", "urllib", "http", "ftplib", "smtplib", "requests", "httpx", "aiohttp"}
        for node in ast.walk(tree):
            if isinstance(node, ast.Import):
                for alias in node.names:
                    root = alias.name.split(".")[0]
                    self.assertNotIn(root, forbidden_net_modules)
            elif isinstance(node, ast.ImportFrom) and node.module:
                root = node.module.split(".")[0]
                self.assertNotIn(root, forbidden_net_modules)

        proc = subprocess.run(
            [sys.executable, str(ATTESTOR_PATH), "--self-test", "--json"],
            capture_output=True,
            text=True,
            timeout=30,
            check=False,
        )
        self.assertEqual(proc.returncode, 0, proc.stderr)
        payload = json.loads(proc.stdout)
        self.assertTrue(payload["ok"])
        self.assertEqual(payload["earned_capability_count"], 8)
        self.assertEqual(payload["raw_sensor_bytes_in_proof"], 0)
        self.assertEqual(payload["verifier_network_bytes"], 0)


if __name__ == "__main__":
    unittest.main()
