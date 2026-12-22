#!/usr/bin/env python3
"""Stdlib-only bare-venv unit tests for scripts/verify_lan_mtls_sync_protocol.py."""

from __future__ import annotations

import contextlib
import io
import ipaddress
import json
import pathlib
import sys
import unittest


SCRIPTS_DIR = pathlib.Path(__file__).resolve().parent.parent
REPO_ROOT = SCRIPTS_DIR.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import verify_lan_mtls_sync_protocol as proto  # noqa: E402


PIN_MAC = "a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f90"
PIN_LOCAL = "11223344556677889900aabbccddeeff11223344556677889900aabbccddeeff"
PIN_WRONG = "ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff"
HASH_1 = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
HASH_2 = "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210"
MAC_SIGNING_SK = bytes([0x42]) * 32
MAC_SIGNING_PK_HEX = proto.ed25519_public_key(MAC_SIGNING_SK).hex()
PI_SIGNING_SK = bytes([0x53]) * 32
PI_SIGNING_PK_HEX = proto.ed25519_public_key(PI_SIGNING_SK).hex()


class TestLanMtlsSyncProtocol(unittest.TestCase):
    """Comprehensive tests for Zero-Cloud Private-LAN mTLS Sync & Offload invariants."""

    def _assert_error_code(self, expected_code: str, fn, *args, **kwargs) -> None:
        with self.assertRaises(proto.LanSyncError) as ctx:
            fn(*args, **kwargs)
        self.assertEqual(
            ctx.exception.code,
            expected_code,
            f"Expected error code '{expected_code}', got '{ctx.exception.code}': {ctx.exception}",
        )

    def _make_mac_pin(self, scopes=("VaultDeltaSync", "LanModelOffload")) -> proto.LanPeerTrustPin:
        return proto.LanPeerTrustPin.create(
            peer_id="mac-studio-home",
            device_name="Mac Studio M3 Ultra",
            cert_sha256_pin=PIN_MAC,
            peer_signing_pubkey_hex=MAC_SIGNING_PK_HEX,
            pq_hybrid_kem_required=True,
            allowed_scopes=scopes,
            paired_at_unix_secs=1734000000,
            session_epoch=1,
        )

    # 1. RFC-1918 + explicit loopback allowlist
    def test_01_rfc1918_and_explicit_loopback_allowlist(self) -> None:
        for ip_str in ("10.0.0.1", "10.255.255.254", "172.16.0.1", "172.31.255.254", "192.168.0.1", "192.168.1.42"):
            res = proto.validate_private_lan_ip(ip_str)
            self.assertEqual(res.addr_class, "rfc1918_ipv4")
            self.assertTrue(res.is_rfc1918)
            self.assertFalse(res.is_loopback)

        for loop4 in ("127.0.0.1", "127.0.0.42", "127.255.255.254"):
            res = proto.validate_private_lan_ip(loop4)
            self.assertEqual(res.addr_class, "loopback_ipv4")
            self.assertTrue(res.is_loopback)
            self.assertFalse(res.is_rfc1918)

        for loop6 in ("::1", "[::1]", "0:0:0:0:0:0:0:1"):
            res = proto.validate_private_lan_ip(loop6)
            self.assertEqual(res.addr_class, "loopback_ipv6")
            self.assertEqual(res.canonical_host, "::1")
            self.assertTrue(res.is_loopback)

    # 2. Boundary addresses outside RFC-1918 rejected
    def test_02_rfc1918_boundaries_outside_are_rejected(self) -> None:
        for outside in ("172.15.255.255", "172.32.0.0", "192.167.255.255", "192.169.0.1", "9.255.255.254", "11.0.0.1"):
            self._assert_error_code(
                "public_wan_or_hostname_blocked",
                proto.validate_private_lan_ip,
                outside,
            )

    # 3. Sweep Python RFC 5737 / is_private quirk explicitly
    def test_03_sweeps_python_is_private_rfc5737_and_reserved_quirk(self) -> None:
        # Confirm why `is_private` cannot be trusted: Python's ipaddress marks TEST-NET as is_private!
        for tn_ip in ("192.0.2.1", "198.51.100.42", "203.0.113.99"):
            self.assertTrue(
                ipaddress.IPv4Address(tn_ip).is_private,
                f"Sanity check: Python stdlib marks {tn_ip} as is_private",
            )
            self._assert_error_code(
                "rfc5737_test_net_blocked",
                proto.validate_private_lan_ip,
                tn_ip,
            )

        for reserved in ("0.0.0.0", "0.1.2.3", "192.0.0.1", "198.18.0.1", "240.0.0.1"):
            self._assert_error_code(
                "unspecified_or_reserved_blocked",
                proto.validate_private_lan_ip,
                reserved,
            )

    # 4. Cloud IMDS IPv4 and AWS IPv6 IMDS hard deny
    def test_04_cloud_imds_ipv4_and_ipv6_hard_denied(self) -> None:
        for imds in ("169.254.169.254", "169.254.0.1", "169.254.254.254", "fd00:ec2::254", "[fd00:ec2::254]"):
            self._assert_error_code(
                "cloud_metadata_imds_blocked",
                proto.validate_private_lan_ip,
                imds,
            )

        # IMDS over cleartext HTTP URI MUST still report primary IMDS SSRF block
        self._assert_error_code(
            "cloud_metadata_imds_blocked",
            proto.parse_lan_peer_endpoint,
            "http://169.254.169.254/latest/meta-data/",
            "EvilImds",
            True,
        )

    # 5. IPv4-mapped IPv6 unwrapping & blocking (IMDS, TEST-NET, WAN, and RFC-1918)
    def test_05_ipv4_mapped_and_compat_ipv6_unwrapping_and_rejection(self) -> None:
        for mapped_imds in (
            "::ffff:169.254.169.254",
            "[::ffff:169.254.169.254]",
            "::ffff:a9fe:a9fe",
            "::169.254.169.254",
            "64:ff9b::169.254.169.254",
        ):
            self._assert_error_code(
                "cloud_metadata_imds_blocked",
                proto.validate_private_lan_ip,
                mapped_imds,
            )

        self._assert_error_code(
            "rfc5737_test_net_blocked",
            proto.validate_private_lan_ip,
            "::ffff:203.0.113.10",
        )
        self._assert_error_code(
            "public_wan_or_hostname_blocked",
            proto.validate_private_lan_ip,
            "::ffff:8.8.8.8",
        )
        self._assert_error_code(
            "ipv4_mapped_ipv6_blocked",
            proto.validate_private_lan_ip,
            "::ffff:192.168.1.50",
        )
        self._assert_error_code(
            "cloud_metadata_imds_blocked",
            proto.parse_lan_peer_endpoint,
            "https://[::ffff:169.254.169.254]:8443",
            "MappedImds",
            True,
        )

    # 6. IPv6 link-local (with and without zone ID) and non-loopback IPv6 prefixes rejected
    def test_06_ipv6_link_local_and_special_prefixes_rejected(self) -> None:
        for ll in ("fe80::1", "[fe80::1]", "fe80::1%en0", "febf::dead:beef"):
            self._assert_error_code(
                "ipv6_link_local_blocked",
                proto.validate_private_lan_ip,
                ll,
            )

        for special_v6 in ("::", "fc00::1", "fd12:3456::1", "2002:c0a8:0101::1", "2001:db8::1", "2001::1"):
            self._assert_error_code(
                "unspecified_or_reserved_blocked",
                proto.validate_private_lan_ip,
                special_v6,
            )

    # 7. CGNAT, multicast, and broadcast hard denied
    def test_07_cgnat_multicast_and_broadcast_rejected(self) -> None:
        for cg in ("100.64.0.1", "100.100.100.200", "100.127.255.254", "::ffff:100.64.0.1"):
            self._assert_error_code("cgnat_blocked", proto.validate_private_lan_ip, cg)

        for mc in ("224.0.0.251", "239.255.255.250", "255.255.255.255", "ff02::1"):
            self._assert_error_code("multicast_or_broadcast_blocked", proto.validate_private_lan_ip, mc)

    # 8. Public WAN IPs and hostnames hard denied
    def test_08_public_wan_and_hostnames_rejected(self) -> None:
        for wan in ("8.8.8.8", "1.1.1.1", "2606:4700:4700::1111", "api.openai.com", "evil.example", "mac-studio.local"):
            self._assert_error_code(
                "public_wan_or_hostname_blocked",
                proto.validate_private_lan_ip,
                wan,
            )

    # 9. Obfuscation, authority smuggling, cleartext HTTP, BiDi, and opt-out default
    def test_09_obfuscation_smuggling_cleartext_and_opt_out_rejected(self) -> None:
        for obf in ("012.0.0.1", "0xa9fea9fe", "2852039166", "192.168.1", "192.168.1.42\u202e"):
            self._assert_error_code("malformed_endpoint", proto.validate_private_lan_ip, obf)

        # Opt-out default (`pairing_opted_in=False`) fails closed even on RFC-1918
        self._assert_error_code(
            "lan_pairing_disabled",
            proto.parse_lan_peer_endpoint,
            "mtls://192.168.1.42:8443",
            "Mac Studio",
            False,
        )

        # Cleartext HTTP rejected
        self._assert_error_code(
            "insecure_transport_scheme",
            proto.parse_lan_peer_endpoint,
            "http://192.168.1.42:8443",
            "Mac Studio",
            True,
        )

        # Userinfo '@' smuggling rejected
        self._assert_error_code(
            "malformed_endpoint",
            proto.parse_lan_peer_endpoint,
            "mtls://192.168.1.10@169.254.169.254:8443",
            "Spoof",
            True,
        )

        # Valid mTLS URI succeeds and canonicalizes cleanly
        ep = proto.parse_lan_peer_endpoint("mtls://[::1]:9443", "Local Sim", True)
        self.assertEqual(ep.canonical_uri(), "mtls://[::1]:9443")

    # 10. Cert-pin mismatch and malformed / all-zero pin rejection
    def test_10_cert_pin_mismatch_and_invalid_pin_rejected(self) -> None:
        pin = self._make_mac_pin()
        ok = pin.verify_handshake(PIN_MAC, True, "VaultDeltaSync")
        self.assertTrue(ok["cert_pin_verified"])

        self._assert_error_code(
            "cert_pin_mismatch",
            pin.verify_handshake,
            PIN_WRONG,
            True,
            "VaultDeltaSync",
        )
        self._assert_error_code(
            "invalid_digest_format",
            proto.LanPeerTrustPin.create,
            "mac",
            "Mac",
            "0" * 64,
            MAC_SIGNING_PK_HEX,
            True,
            ("VaultDeltaSync",),
            1734000000,
            1,
        )
        self._assert_error_code(
            "invalid_digest_format",
            proto.LanPeerTrustPin.create,
            "mac",
            "Mac",
            "not-a-sha256",
            MAC_SIGNING_PK_HEX,
            True,
            ("VaultDeltaSync",),
            1734000000,
            1,
        )

    # 11. PQ hybrid downgrade and weak shared secret rejection
    def test_11_pq_hybrid_enforcement_and_session_derivation(self) -> None:
        pin = self._make_mac_pin()
        self._assert_error_code(
            "pq_hybrid_required",
            pin.verify_handshake,
            PIN_MAC,
            False,
            "VaultDeltaSync",
        )
        self._assert_error_code(
            "weak_shared_secret",
            pin.derive_hybrid_session_id,
            PIN_LOCAL,
            b"\x00" * 32,
            b"\x07" * 32,
        )
        sid1 = pin.derive_hybrid_session_id(PIN_LOCAL, b"\x03" * 32, b"\x09" * 32)
        sid2 = pin.derive_hybrid_session_id(PIN_LOCAL, b"\x03" * 32, b"\x09" * 32)
        self.assertEqual(len(sid1), 64)
        self.assertEqual(sid1, sid2)

    # 12. Least-privilege per-peer capability scope isolation
    def test_12_capability_scope_isolation(self) -> None:
        pi_pin = proto.LanPeerTrustPin.create(
            "attic-pi-sdr",
            "Attic Pi RTL-SDR",
            PIN_MAC,
            PI_SIGNING_PK_HEX,
            True,
            ("RtlSdrRxStream",),
            1734000000,
            1,
        )
        self._assert_error_code(
            "capability_scope_denied",
            pi_pin.verify_handshake,
            PIN_MAC,
            True,
            "VaultDeltaSync",
        )
        self._assert_error_code(
            "capability_scope_denied",
            pi_pin.verify_handshake,
            PIN_MAC,
            True,
            "LanModelOffload",
        )
        ok = pi_pin.verify_handshake(PIN_MAC, True, "RtlSdrRxStream")
        self.assertEqual(ok["authorized_scope"], "RtlSdrRxStream")

    # 13. L3_BURNABLE sync refusal, partition helper, and offload refusal
    def test_13_l3_burnable_sync_and_offload_refusal(self) -> None:
        normal = proto.SyncDeltaChunk.from_ciphertext(
            "workspace/CANONICAL.md",
            "canonical_markdown",
            "L1_PERSONAL_ENCRYPTED",
            1734000100000,
            bytes([0x11]) * 64,
        )
        burnable = proto.SyncDeltaChunk.create(
            "burnable/consult-001", "personal_note", "L3_BURNABLE", 1734000100500, HASH_2, 4096
        )
        self.assertFalse(normal.sync_blocked_burnable)
        self.assertTrue(burnable.sync_blocked_burnable)

        self._assert_error_code(
            "burnable_record_sync_refused",
            proto.SyncDeltaEnvelope.build,
            "mac-studio-home",
            1,
            1,
            [normal, burnable],
            MAC_SIGNING_SK,
        )

        eligible, blocked = proto.filter_burnable_records([normal, burnable])
        self.assertEqual(len(eligible), 1)
        self.assertEqual(len(blocked), 1)
        self.assertTrue(blocked[0]["sync_blocked_burnable"])
        self.assertEqual(blocked[0]["synced_bytes"], 0)
        self.assertEqual(blocked[0]["record_id"], "burnable/consult-001")

        # Burnable audio must also be refused for LAN AI offload
        mac_pin = self._make_mac_pin()
        ep = proto.parse_lan_peer_endpoint("mtls://192.168.1.42:8443", "Mac Studio", True)
        guard = proto.PeerReplayGuard()
        burn_offload = proto.LanOffloadRequest(
            request_id="req-burn-whisper",
            peer_id="mac-studio-home",
            endpoint=ep,
            workload_kind="WhisperLargeV3Turbo",
            workload_params={"audio_duration_secs": 30},
            source_privacy_tier="L3_BURNABLE",
            session_epoch=1,
            sequence_nonce=1,
            payload_sha256=HASH_1,
            lan_payload_bytes=480000,
            wan_egress_bytes=0,
        )
        self._assert_error_code(
            "burnable_record_sync_refused",
            proto.verify_lan_offload_request,
            burn_offload,
            mac_pin,
            PIN_MAC,
            True,
            guard,
        )

    # 14. Sync envelope verification + Merkle root tamper detection
    def test_14_sync_envelope_merkle_verification_and_tamper_detection(self) -> None:
        mac_pin = self._make_mac_pin()
        guard = proto.PeerReplayGuard()
        c1 = proto.SyncDeltaChunk.from_ciphertext(
            "workspace/CANONICAL.md",
            "canonical_markdown",
            "L1_PERSONAL_ENCRYPTED",
            1734000200000,
            bytes([0xAA]) * 128,
        )
        c2 = proto.SyncDeltaChunk.from_ciphertext(
            "receipts/pq-0001",
            "pq_signed_receipt",
            "L1_PERSONAL_ENCRYPTED",
            1734000200100,
            bytes([0xBB]) * 64,
        )
        env = proto.SyncDeltaEnvelope.build("mac-studio-home", 1, 1, [c1, c2], MAC_SIGNING_SK)
        self.assertEqual(env.wan_egress_bytes, 0)
        self.assertEqual(env.lan_bytes_transferred, 192)

        tampered = proto.SyncDeltaEnvelope(
            peer_id=env.peer_id,
            session_epoch=env.session_epoch,
            sequence_nonce=env.sequence_nonce,
            merkle_root_sha256=PIN_WRONG,
            chunks=env.chunks,
            envelope_signature_hex=env.envelope_signature_hex,
            pq_receipt_signature_sha256=env.pq_receipt_signature_sha256,
            lan_bytes_transferred=env.lan_bytes_transferred,
            wan_egress_bytes=0,
            sync_blocked_burnable=False,
        )
        self._assert_error_code(
            "merkle_root_mismatch",
            proto.verify_sync_delta_envelope,
            tampered,
            mac_pin,
            PIN_MAC,
            True,
            guard,
        )
        # Watermark must NOT have advanced on tampered packet!
        self.assertEqual(guard.last_nonce("mac-studio-home", 1), 0)

        receipt = proto.verify_sync_delta_envelope(env, mac_pin, PIN_MAC, True, guard)
        self.assertEqual(receipt["accepted_nonce"], 1)
        self.assertEqual(receipt["lan_bytes_transferred"], 192)
        self.assertEqual(receipt["wan_egress_bytes"], 0)
        self.assertEqual(receipt["chunk_count"], 2)

    # 15. Replay-nonce rejection & session epoch mismatch
    def test_15_replay_nonce_monotonicity_and_epoch_mismatch(self) -> None:
        mac_pin = self._make_mac_pin()
        guard = proto.PeerReplayGuard()
        chunk = proto.SyncDeltaChunk.from_ciphertext(
            "crm/deal-042",
            "crm_deal_record",
            "L1_PERSONAL_ENCRYPTED",
            1734000300000,
            bytes([0x55]) * 48,
        )

        # Nonce 0 rejected at build time
        self._assert_error_code(
            "replay_nonce_rejected",
            proto.SyncDeltaEnvelope.build,
            "mac-studio-home",
            1,
            0,
            [chunk],
            MAC_SIGNING_SK,
        )

        env5 = proto.SyncDeltaEnvelope.build("mac-studio-home", 1, 5, [chunk], MAC_SIGNING_SK)
        proto.verify_sync_delta_envelope(env5, mac_pin, PIN_MAC, True, guard)
        self.assertEqual(guard.last_nonce("mac-studio-home", 1), 5)

        # Exact replay (nonce 5) rejected
        self._assert_error_code(
            "replay_nonce_rejected",
            proto.verify_sync_delta_envelope,
            env5,
            mac_pin,
            PIN_MAC,
            True,
            guard,
        )

        # Regressed nonce (nonce 4) rejected
        env4 = proto.SyncDeltaEnvelope.build("mac-studio-home", 1, 4, [chunk], MAC_SIGNING_SK)
        self._assert_error_code(
            "replay_nonce_rejected",
            proto.verify_sync_delta_envelope,
            env4,
            mac_pin,
            PIN_MAC,
            True,
            guard,
        )

        # Wrong session epoch rejected
        env_bad_epoch = proto.SyncDeltaEnvelope.build(
            "mac-studio-home", 2, 6, [chunk], MAC_SIGNING_SK
        )
        self._assert_error_code(
            "session_epoch_mismatch",
            proto.verify_sync_delta_envelope,
            env_bad_epoch,
            mac_pin,
            PIN_MAC,
            True,
            guard,
        )

    # 16. WAN egress > 0 violation refused on sync and offload
    def test_16_wan_egress_nonzero_violation_refused(self) -> None:
        mac_pin = self._make_mac_pin()
        guard = proto.PeerReplayGuard()
        chunk = proto.SyncDeltaChunk.from_ciphertext(
            "notes/n1",
            "personal_note",
            "L1_PERSONAL_ENCRYPTED",
            1734000400000,
            bytes([0x66]) * 40,
        )
        env = proto.SyncDeltaEnvelope.build("mac-studio-home", 1, 1, [chunk], MAC_SIGNING_SK)
        leaky_env = proto.SyncDeltaEnvelope(
            peer_id=env.peer_id,
            session_epoch=env.session_epoch,
            sequence_nonce=env.sequence_nonce,
            merkle_root_sha256=env.merkle_root_sha256,
            chunks=env.chunks,
            envelope_signature_hex=env.envelope_signature_hex,
            pq_receipt_signature_sha256=env.pq_receipt_signature_sha256,
            lan_bytes_transferred=env.lan_bytes_transferred,
            wan_egress_bytes=42,
            sync_blocked_burnable=False,
        )
        self._assert_error_code(
            "wan_egress_violation",
            proto.verify_sync_delta_envelope,
            leaky_env,
            mac_pin,
            PIN_MAC,
            True,
            guard,
        )

        ep = proto.parse_lan_peer_endpoint("mtls://192.168.1.42:8443", "Mac Studio", True)
        leaky_offload = proto.LanOffloadRequest(
            request_id="req-wan-leak",
            peer_id="mac-studio-home",
            endpoint=ep,
            workload_kind="LfmCoderLan",
            workload_params={"model_id": "qwen2.5-coder-32b-q4", "max_context_tokens": 8192, "max_output_tokens": 1024},
            source_privacy_tier="L1_PERSONAL_ENCRYPTED",
            session_epoch=1,
            sequence_nonce=1,
            payload_sha256=HASH_1,
            lan_payload_bytes=2048,
            wan_egress_bytes=1,
        )
        self._assert_error_code(
            "wan_egress_violation",
            proto.verify_lan_offload_request,
            leaky_offload,
            mac_pin,
            PIN_MAC,
            True,
            guard,
        )

    # 17. RTL-SDR LAN stream enforces tx_allowed=False, band bounds, and quarantine tag
    def test_17_rtl_sdr_rx_only_tx_forbidden_and_band_bounds(self) -> None:
        pi_pin = proto.LanPeerTrustPin.create(
            "attic-pi-sdr",
            "Attic Pi RTL-SDR",
            PIN_MAC,
            PI_SIGNING_PK_HEX,
            True,
            ("RtlSdrRxStream",),
            1734000000,
            1,
        )
        ep = proto.parse_lan_peer_endpoint("mtls://10.0.0.25:8443", "Attic Pi", True)
        guard = proto.PeerReplayGuard()

        # tx_allowed=True unconditionally refused
        tx_req = proto.LanOffloadRequest(
            request_id="sdr-tx-attempt",
            peer_id="attic-pi-sdr",
            endpoint=ep,
            workload_kind="RtlSdrRxStreamOnly",
            workload_params={"center_freq_mhz": 433, "sample_rate_hz": 1024000, "tx_allowed": True},
            source_privacy_tier="L1_PERSONAL_ENCRYPTED",
            session_epoch=1,
            sequence_nonce=1,
            payload_sha256=HASH_1,
            lan_payload_bytes=128,
            wan_egress_bytes=0,
        )
        self._assert_error_code(
            "rtl_sdr_tx_forbidden",
            proto.verify_lan_offload_request,
            tx_req,
            pi_pin,
            PIN_MAC,
            True,
            guard,
        )
        self.assertEqual(guard.last_nonce("attic-pi-sdr", 1), 0)

        # Out-of-bounds frequency rejected (23 MHz and 1767 MHz)
        for bad_freq in (23, 1767):
            bad_freq_req = proto.LanOffloadRequest(
                request_id=f"sdr-bad-{bad_freq}",
                peer_id="attic-pi-sdr",
                endpoint=ep,
                workload_kind="RtlSdrRxStreamOnly",
                workload_params={"center_freq_mhz": bad_freq, "sample_rate_hz": 1024000, "tx_allowed": False},
                source_privacy_tier="L1_PERSONAL_ENCRYPTED",
                session_epoch=1,
                sequence_nonce=1,
                payload_sha256=HASH_1,
                lan_payload_bytes=128,
                wan_egress_bytes=0,
            )
            self._assert_error_code(
                "rtl_sdr_frequency_out_of_bounds",
                proto.verify_lan_offload_request,
                bad_freq_req,
                pi_pin,
                PIN_MAC,
                True,
                guard,
            )

        # Valid 1090 MHz ADS-B RX-only stream succeeds with quarantine tag
        rx_req = proto.LanOffloadRequest(
            request_id="sdr-rx-1090",
            peer_id="attic-pi-sdr",
            endpoint=ep,
            workload_kind="RtlSdrRxStreamOnly",
            workload_params={"center_freq_mhz": 1090, "sample_rate_hz": 2000000, "tx_allowed": False},
            source_privacy_tier="L1_PERSONAL_ENCRYPTED",
            session_epoch=1,
            sequence_nonce=1,
            payload_sha256=HASH_1,
            lan_payload_bytes=256,
            wan_egress_bytes=0,
        )
        auth = proto.verify_lan_offload_request(rx_req, pi_pin, PIN_MAC, True, guard)
        self.assertFalse(auth["tx_allowed"])
        self.assertEqual(auth["wan_egress_bytes"], 0)
        self.assertEqual(auth["taint_quarantine_tag"], proto.UNTRUSTED_SENSOR_QUARANTINE_TAG)

    # 18. AI LAN offload: Whisper-Large-v3-Turbo, 32B LfmCoderLan, MedGemma VisionVlmLan
    def test_18_ai_lan_offload_workloads_and_medgemma_disclaimer(self) -> None:
        mac_pin = self._make_mac_pin(("LanModelOffload",))
        ep = proto.parse_lan_peer_endpoint("mtls://192.168.1.42:8443", "Mac Studio", True)
        guard = proto.PeerReplayGuard()

        whisper_auth = proto.verify_lan_offload_request(
            proto.LanOffloadRequest(
                request_id="req-whisper-1",
                peer_id="mac-studio-home",
                endpoint=ep,
                workload_kind="WhisperLargeV3Turbo",
                workload_params={"audio_duration_secs": 120, "language_hint": "en"},
                source_privacy_tier="L1_PERSONAL_ENCRYPTED",
                session_epoch=1,
                sequence_nonce=1,
                payload_sha256=HASH_1,
                lan_payload_bytes=1920000,
                wan_egress_bytes=0,
            ),
            mac_pin,
            PIN_MAC,
            True,
            guard,
        )
        self.assertEqual(whisper_auth["taint_quarantine_tag"], proto.UNTRUSTED_AUDIO_QUARANTINE_TAG)
        self.assertEqual(whisper_auth["wan_egress_bytes"], 0)

        coder_auth = proto.verify_lan_offload_request(
            proto.LanOffloadRequest(
                request_id="req-coder-32b",
                peer_id="mac-studio-home",
                endpoint=ep,
                workload_kind="LfmCoderLan",
                workload_params={"model_id": "qwen2.5-coder-32b-q4", "max_context_tokens": 32768, "max_output_tokens": 4096},
                source_privacy_tier="L1_PERSONAL_ENCRYPTED",
                session_epoch=1,
                sequence_nonce=2,
                payload_sha256=HASH_2,
                lan_payload_bytes=16384,
                wan_egress_bytes=0,
            ),
            mac_pin,
            PIN_MAC,
            True,
            guard,
        )
        self.assertEqual(coder_auth["accepted_nonce"], 2)

        # MedGemma without non_diagnostic_disclaimer_ack rejected
        self._assert_error_code(
            "offload_payload_invalid",
            proto.verify_lan_offload_request,
            proto.LanOffloadRequest(
                request_id="req-medgemma-unacked",
                peer_id="mac-studio-home",
                endpoint=ep,
                workload_kind="VisionVlmLan",
                workload_params={
                    "model_id": "medgemma-2-e4b-it-ud-q4-k-xl",
                    "image_tile_count": 2,
                    "non_diagnostic_disclaimer_ack": False,
                },
                source_privacy_tier="L2_SENSITIVE_CLINICAL_OR_FINANCE",
                session_epoch=1,
                sequence_nonce=3,
                payload_sha256=HASH_1,
                lan_payload_bytes=512000,
                wan_egress_bytes=0,
            ),
            mac_pin,
            PIN_MAC,
            True,
            guard,
        )

        # MedGemma with ack succeeds
        med_auth = proto.verify_lan_offload_request(
            proto.LanOffloadRequest(
                request_id="req-medgemma-acked",
                peer_id="mac-studio-home",
                endpoint=ep,
                workload_kind="VisionVlmLan",
                workload_params={
                    "model_id": "medgemma-2-e4b-it-ud-q4-k-xl",
                    "image_tile_count": 2,
                    "non_diagnostic_disclaimer_ack": True,
                },
                source_privacy_tier="L2_SENSITIVE_CLINICAL_OR_FINANCE",
                session_epoch=1,
                sequence_nonce=3,
                payload_sha256=HASH_1,
                lan_payload_bytes=512000,
                wan_egress_bytes=0,
            ),
            mac_pin,
            PIN_MAC,
            True,
            guard,
        )
        self.assertEqual(med_auth["accepted_nonce"], 3)
        self.assertEqual(med_auth["wan_egress_bytes"], 0)

    # 19. CLI --self-test --json & --check-ip + repo docs/Rust parity
    def test_19_cli_self_test_and_repo_artifact_parity(self) -> None:
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            rc = proto.main(["--self-test", "--repo-root", str(REPO_ROOT), "--json"])
        self.assertEqual(rc, 0)
        report = json.loads(buf.getvalue())
        self.assertTrue(report["all_passed"])
        self.assertEqual(report["wan_egress_bytes"], 0)
        self.assertEqual(report["checks_passed"], report["checks_total"])
        self.assertGreaterEqual(report["checks_total"], 8)

        # CLI --check-ip returns 0 for RFC-1918 and 1 for IMDS
        out_ok = io.StringIO()
        with contextlib.redirect_stdout(out_ok):
            rc_ok = proto.main(["--check-ip", "192.168.1.42", "--json"])
        self.assertEqual(rc_ok, 0)
        self.assertTrue(json.loads(out_ok.getvalue())["allowed"])

        out_deny = io.StringIO()
        with contextlib.redirect_stdout(out_deny):
            rc_deny = proto.main(["--check-ip", "::ffff:169.254.169.254", "--json"])
        self.assertEqual(rc_deny, 1)
        payload = json.loads(out_deny.getvalue())
        self.assertFalse(payload["allowed"])
        self.assertEqual(payload["code"], "cloud_metadata_imds_blocked")

    # 20. Cross-language Rust <-> Python SHA-256 Merkle root & Ed25519 envelope parity
    def test_20_cross_language_rust_python_merkle_root_parity(self) -> None:
        self.assertEqual(
            proto.compute_merkle_root([]),
            "cf8681b60baec65b1010beedf8914ec57e5d41bedc28451c2aab92357614dbae",
        )
        chunk = proto.SyncDeltaChunk.from_ciphertext(
            "workspace/CANONICAL.md",
            "canonical_markdown",
            "L1_PERSONAL_ENCRYPTED",
            1734000000000,
            bytes([0x42]) * 32,
        )
        self.assertEqual(
            chunk.ciphertext_sha256,
            "425ed4e4a36b30ea21b90e21c712c649e8214c29b7eaf68089d1039c6e55384c",
        )
        self.assertEqual(
            proto.compute_merkle_root([chunk]),
            "5d9c9e842594b9d4e626afb6a7944be9fde7afdcc09d274e337061bc54565cb5",
        )
        self.assertEqual(
            proto.compute_merkle_root([chunk, chunk]),
            "6ddd2852cc07468d159745056636dabcf12e152058631cf71706e07b6ad825b1",
        )
        env = proto.SyncDeltaEnvelope.build("mac-studio-home", 1, 1, [chunk], MAC_SIGNING_SK)
        self.assertEqual(
            MAC_SIGNING_PK_HEX,
            "2152f8d19b791d24453242e15f2eab6cb7cffa7b6a5ed30097960e069881db12",
        )
        self.assertEqual(
            env.envelope_signature_hex,
            "5536260b942f0eb341a36c5df7ee5ba96cef7e814653ad15937f8de676d1979d274cc142282f648e6d58bd5f824fa0f9a9ae26ddaebb3d031c0066a76b2f9306",
        )
        self.assertEqual(
            env.pq_receipt_signature_sha256,
            "d18fb1451d81f8f5f74e6dbc5d00beb178ae9bb2c68a0848c00dbe627e4bf1ee",
        )

    # 21. Bug 10 regression: ciphertext, Ed25519 signature, and measured byte count required
    def test_21_sync_envelope_requires_ciphertext_signature_and_measured_byte_count(self) -> None:
        mac_pin = self._make_mac_pin()
        guard = proto.PeerReplayGuard()

        # 1. Empty chunks or missing/short/tampered ciphertext_hex fails closed without advancing guard!
        self._assert_error_code(
            "empty_sync_envelope",
            proto.SyncDeltaEnvelope.build,
            "mac-studio-home",
            1,
            1,
            [],
            MAC_SIGNING_SK,
        )
        self._assert_error_code(
            "invalid_ciphertext_payload",
            proto.SyncDeltaChunk.from_ciphertext,
            "workspace/short",
            "canonical_markdown",
            "L1_PERSONAL_ENCRYPTED",
            1734000200000,
            bytes([0x11]) * 28,
        )
        self._assert_error_code(
            "invalid_ciphertext_payload",
            proto.SyncDeltaChunk.create,
            "workspace/no-ct",
            "canonical_markdown",
            "L1_PERSONAL_ENCRYPTED",
            1734000200000,
            HASH_1,
            64,
        )

        c1 = proto.SyncDeltaChunk.from_ciphertext(
            "workspace/CANONICAL.md",
            "canonical_markdown",
            "L1_PERSONAL_ENCRYPTED",
            1734000200000,
            bytes([0x3A]) * 45,
        )
        c2 = proto.SyncDeltaChunk.from_ciphertext(
            "crm/deal-042",
            "crm_deal_record",
            "L1_PERSONAL_ENCRYPTED",
            1734000200050,
            bytes([0x7C]) * 33,
        )
        valid_env = proto.SyncDeltaEnvelope.build(
            "mac-studio-home", 1, 1, [c1, c2], MAC_SIGNING_SK
        )
        self.assertEqual(valid_env.lan_bytes_transferred, 78)

        empty_env = proto.SyncDeltaEnvelope(
            peer_id=valid_env.peer_id,
            session_epoch=valid_env.session_epoch,
            sequence_nonce=valid_env.sequence_nonce,
            merkle_root_sha256=valid_env.merkle_root_sha256,
            chunks=(),
            envelope_signature_hex=valid_env.envelope_signature_hex,
            pq_receipt_signature_sha256=valid_env.pq_receipt_signature_sha256,
            lan_bytes_transferred=0,
            wan_egress_bytes=0,
            sync_blocked_burnable=False,
        )
        self._assert_error_code(
            "empty_sync_envelope",
            proto.verify_sync_delta_envelope,
            empty_env,
            mac_pin,
            PIN_MAC,
            True,
            guard,
        )
        self.assertEqual(guard.last_nonce("mac-studio-home", 1), 0)

        tampered_chunk = proto.SyncDeltaChunk(
            record_id=c1.record_id,
            kind=c1.kind,
            privacy_tier=c1.privacy_tier,
            hlc_timestamp_ms=c1.hlc_timestamp_ms,
            ciphertext_hex=(bytes([0x3B]) * 45).hex(),
            ciphertext_sha256=c1.ciphertext_sha256,
            ciphertext_bytes=c1.ciphertext_bytes,
            sync_blocked_burnable=False,
        )
        tampered_ct_env = proto.SyncDeltaEnvelope(
            peer_id=valid_env.peer_id,
            session_epoch=valid_env.session_epoch,
            sequence_nonce=valid_env.sequence_nonce,
            merkle_root_sha256=valid_env.merkle_root_sha256,
            chunks=(tampered_chunk, c2),
            envelope_signature_hex=valid_env.envelope_signature_hex,
            pq_receipt_signature_sha256=valid_env.pq_receipt_signature_sha256,
            lan_bytes_transferred=valid_env.lan_bytes_transferred,
            wan_egress_bytes=0,
            sync_blocked_burnable=False,
        )
        self._assert_error_code(
            "invalid_ciphertext_payload",
            proto.verify_sync_delta_envelope,
            tampered_ct_env,
            mac_pin,
            PIN_MAC,
            True,
            guard,
        )
        self.assertEqual(guard.last_nonce("mac-studio-home", 1), 0)

        # 2. Missing, invalid, or wrong-signer envelope_signature_hex fails closed without advancing guard!
        unsigned_env = proto.SyncDeltaEnvelope(
            peer_id=valid_env.peer_id,
            session_epoch=valid_env.session_epoch,
            sequence_nonce=valid_env.sequence_nonce,
            merkle_root_sha256=valid_env.merkle_root_sha256,
            chunks=valid_env.chunks,
            envelope_signature_hex="",
            pq_receipt_signature_sha256=valid_env.pq_receipt_signature_sha256,
            lan_bytes_transferred=valid_env.lan_bytes_transferred,
            wan_egress_bytes=0,
            sync_blocked_burnable=False,
        )
        self._assert_error_code(
            "envelope_signature_invalid",
            proto.verify_sync_delta_envelope,
            unsigned_env,
            mac_pin,
            PIN_MAC,
            True,
            guard,
        )
        self.assertEqual(guard.last_nonce("mac-studio-home", 1), 0)

        wrong_signer_env = proto.SyncDeltaEnvelope.build(
            "mac-studio-home", 1, 1, [c1, c2], PI_SIGNING_SK
        )
        self._assert_error_code(
            "envelope_signature_invalid",
            proto.verify_sync_delta_envelope,
            wrong_signer_env,
            mac_pin,
            PIN_MAC,
            True,
            guard,
        )
        self.assertEqual(guard.last_nonce("mac-studio-home", 1), 0)

        # 3. Caller-manipulated lan_bytes_transferred fails closed without advancing guard!
        for faked_bytes in (0, 77, 79, 999999):
            faked_env = proto.SyncDeltaEnvelope(
                peer_id=valid_env.peer_id,
                session_epoch=valid_env.session_epoch,
                sequence_nonce=valid_env.sequence_nonce,
                merkle_root_sha256=valid_env.merkle_root_sha256,
                chunks=valid_env.chunks,
                envelope_signature_hex=valid_env.envelope_signature_hex,
                pq_receipt_signature_sha256=valid_env.pq_receipt_signature_sha256,
                lan_bytes_transferred=faked_bytes,
                wan_egress_bytes=0,
                sync_blocked_burnable=False,
            )
            self._assert_error_code(
                "byte_count_mismatch",
                proto.verify_sync_delta_envelope,
                faked_env,
                mac_pin,
                PIN_MAC,
                True,
                guard,
            )
            self.assertEqual(guard.last_nonce("mac-studio-home", 1), 0)

        # 4. Valid signed ciphertext envelope verifies and reports exact measured bytes (78 B)!
        receipt = proto.verify_sync_delta_envelope(valid_env, mac_pin, PIN_MAC, True, guard)
        self.assertEqual(receipt["accepted_nonce"], 1)
        self.assertEqual(receipt["chunk_count"], 2)
        self.assertEqual(receipt["lan_bytes_transferred"], 78)
        self.assertEqual(receipt["wan_egress_bytes"], 0)
        self.assertEqual(guard.last_nonce("mac-studio-home", 1), 1)


if __name__ == "__main__":
    unittest.main()
