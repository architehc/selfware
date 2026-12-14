#!/usr/bin/env python3
"""Comprehensive Real-Use-Case E2E Test Suite for Sovereign HF Trending Search,
Safe 6-Stage Atomic Model Upgrade Manager, 2,000-Row Dataset, and Sealed Bench-32.

100% Python 3.9+ standard-library only (bare `--without-pip` venv compatible).
Covers 18 real-world E2E scenarios (Use Cases 1-16 + 12-DG/HWI1 + CLI loopback E2E).
"""

from __future__ import annotations

import hashlib
import json
import pathlib
import subprocess
import sys
import tempfile
import unittest
from typing import Any, Dict, List, Tuple

TESTS_DIR = pathlib.Path(__file__).resolve().parent
SCRIPTS_DIR = TESTS_DIR.parent
REPO_ROOT = SCRIPTS_DIR.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import dataset_reliability_gatekeeper as gk  # noqa: E402
import generate_model_upgrade_search_dataset as dsgen  # noqa: E402
import hf_trending_and_model_upgrade as hfmod  # noqa: E402


def _make_candidate_from_bytes(
    payload: bytes,
    *,
    model_id: str = "functiongemma-270m-master",
    version: str = "5.1.0",
    filename: str = "fg270m-v5.1.gguf",
    download_url: str = "https://huggingface.co/selfware/fg270m/resolve/main/fg270m-v5.1.gguf",
    sha256_override: Any = "__COMPUTE__",
    license_spdx: str = "gemma-terms",
    kv_precision: str = "gsq_q4_0",
    artifact_kind: str = "llm_gguf",
    category: str = hfmod.CATEGORY_CODING_SMALL_LLMS,
    params_billions: float = 0.27,
    requires_safety_anchor: bool = True,
) -> hfmod.ModelCandidate:
    digest = (
        hashlib.sha256(payload).hexdigest()
        if sha256_override == "__COMPUTE__"
        else sha256_override
    )
    return hfmod.ModelCandidate(
        model_id=model_id,
        repo_id=f"selfware/{model_id}",
        display_name=f"{model_id} {version}",
        category=category,
        artifact_kind=artifact_kind,
        version=version,
        filename=filename,
        quant_format="AWQ-RCO-MXFP4",
        params_billions=params_billions,
        size_bytes=len(payload),
        sha256=digest,
        license_spdx=license_spdx,
        default_kv_precision=kv_precision,
        download_url=download_url,
        requires_safety_anchor=requires_safety_anchor,
    )


class TestHFTrendingAndSafeModelUpgrade(unittest.TestCase):
    """18 real-use-case E2E bare-venv tests covering discovery, privacy, upgrade, rollback & corpus."""

    # --- Use Case 1: iPhone X (3 GB) searches HF trending GGUFs ---
    def test_uc01_iphone_x_3gb_trending_search_verdicts(self) -> None:
        catalog = {c.model_id: c for c in hfmod.build_offline_verified_catalog()}
        # With LAN Mac peer -> 8B & 12B are LAN_OFFLOAD_ONLY
        v_8b_lan = hfmod.score_model_for_device(
            catalog["qwen3-8b-q4_k_m"],
            ram_mb=3072,
            free_disk_mb=16384,
            device_group="dg1_ios_floor_tablet",
            has_lan_mac_peer=True,
        )
        v_12b_lan = hfmod.score_model_for_device(
            catalog["gemma-3-12b-it-q4_k_m"],
            ram_mb=3072,
            free_disk_mb=32768,
            device_group="dg1_ios_floor_tablet",
            has_lan_mac_peer=True,
        )
        self.assertEqual(v_8b_lan.verdict, hfmod.VERDICT_LAN_OFFLOAD_ONLY)
        self.assertTrue(v_8b_lan.lan_offload_recommended)
        self.assertFalse(v_8b_lan.installable_locally)
        self.assertEqual(v_12b_lan.verdict, hfmod.VERDICT_LAN_OFFLOAD_ONLY)

        # Without LAN Mac peer -> 8B & 12B are BLOCKED_OOM
        v_8b_oom = hfmod.score_model_for_device(
            catalog["qwen3-8b-q4_k_m"],
            ram_mb=3072,
            free_disk_mb=16384,
            device_group="dg1_ios_floor_tablet",
            has_lan_mac_peer=False,
        )
        v_12b_oom = hfmod.score_model_for_device(
            catalog["gemma-3-12b-it-q4_k_m"],
            ram_mb=3072,
            free_disk_mb=32768,
            device_group="dg1_ios_floor_tablet",
            has_lan_mac_peer=False,
        )
        self.assertEqual(v_8b_oom.verdict, hfmod.VERDICT_BLOCKED_OOM)
        self.assertEqual(v_12b_oom.verdict, hfmod.VERDICT_BLOCKED_OOM)

        # FunctionGemma-270M & Moonshine-Tiny -> FIT_FAST on 3 GB iPhone X!
        v_fg = hfmod.score_model_for_device(
            catalog["functiongemma-270m-v5.0-master"],
            ram_mb=3072,
            free_disk_mb=16384,
            device_group="dg1_ios_floor_tablet",
            has_lan_mac_peer=False,
        )
        v_stt = hfmod.score_model_for_device(
            catalog["moonshine-tiny-q4"],
            ram_mb=3072,
            free_disk_mb=16384,
            device_group="dg1_ios_floor_tablet",
            has_lan_mac_peer=False,
        )
        self.assertEqual(v_fg.verdict, hfmod.VERDICT_FIT_FAST)
        self.assertTrue(v_fg.installable_locally)
        self.assertEqual(v_fg.selected_kv_precision, "turboquant_k3v2")
        self.assertEqual(v_stt.verdict, hfmod.VERDICT_FIT_FAST)
        self.assertTrue(v_stt.installable_locally)

    # --- Use Case 2: 16 GB flagship searches coding & vision models ---
    def test_uc02_flagship_16gb_coding_and_vision_fit_fast(self) -> None:
        client = hfmod.HuggingFaceTrendingClient()
        flagship = hfmod.DeviceHardwareContext(
            ram_mb=16384,
            free_disk_mb=65536,
            device_group="dg7_android_flagship_vulkan",
            has_lan_mac_peer=False,
        )
        coding_res = client.search(
            category=hfmod.CATEGORY_CODING_SMALL_LLMS,
            airplane_mode=True,
            device=flagship,
        )
        vision_res = client.search(
            category=hfmod.CATEGORY_VISION_SEGMENTATION_VLM,
            airplane_mode=True,
            device=flagship,
        )
        coding_by_id = {r["candidate"]["model_id"]: r["hardware_fit"] for r in coding_res.results}
        vision_by_id = {r["candidate"]["model_id"]: r["hardware_fit"] for r in vision_res.results}

        self.assertIn("lfm3-1.7b-gsq-iq4_xs_rco", coding_by_id)
        self.assertEqual(coding_by_id["lfm3-1.7b-gsq-iq4_xs_rco"]["verdict"], hfmod.VERDICT_FIT_FAST)
        self.assertGreater(coding_by_id["lfm3-1.7b-gsq-iq4_xs_rco"]["kv_4bit_budget_mb"], 0)
        self.assertIn(
            coding_by_id["lfm3-1.7b-gsq-iq4_xs_rco"]["selected_kv_precision"],
            hfmod.DH2_ALLOWED_MOBILE_KV_PRECISIONS,
        )

        self.assertIn("mirage-ui-51m-cact-q2", vision_by_id)
        self.assertEqual(vision_by_id["mirage-ui-51m-cact-q2"]["verdict"], hfmod.VERDICT_FIT_FAST)
        self.assertEqual(vision_by_id["mirage-ui-51m-cact-q2"]["selected_kv_precision"], "n/a_vision_encoder")

    # --- Use Case 3: Airplane Mode search -> 0 B outbound network, honest offline cache ---
    def test_uc03_airplane_mode_zero_egress_offline_fallback(self) -> None:
        network_calls: List[str] = []

        def _forbidden_fetcher(url: str, hdrs: Dict[str, str]) -> Tuple[int, bytes]:
            network_calls.append(url)
            raise AssertionError("Network fetcher MUST NEVER be invoked in Airplane Mode!")

        client = hfmod.HuggingFaceTrendingClient(http_fetcher=_forbidden_fetcher)
        dev = hfmod.DeviceHardwareContext(
            ram_mb=6144, free_disk_mb=16384, device_group="dg2_ios_mid_iphone"
        )
        res = client.search(
            category=hfmod.CATEGORY_TRENDING_GGUF_GSQ,
            explicit_user_opt_in=True,
            airplane_mode=True,
            device=dev,
        )
        self.assertTrue(res.ok)
        self.assertEqual(res.status, "offline_airplane_fallback")
        self.assertEqual(res.source, "offline_verified_local_cache")
        self.assertEqual(res.outbound_egress_bytes, 0)
        self.assertEqual(res.ambient_egress_bytes, 0)
        self.assertIsNone(res.request_url)
        self.assertEqual(res.request_headers, {})
        self.assertEqual(network_calls, [])
        self.assertGreaterEqual(len(res.results), 5)

    # --- Use Case 4: Ambient background search without explicit_user_opt_in=True blocked fail-closed ---
    def test_uc04_ambient_search_without_opt_in_blocked_fail_closed(self) -> None:
        network_calls: List[str] = []

        def _forbidden_fetcher(url: str, hdrs: Dict[str, str]) -> Tuple[int, bytes]:
            network_calls.append(url)
            raise AssertionError("Ambient search without opt-in MUST NOT touch network!")

        client = hfmod.HuggingFaceTrendingClient(http_fetcher=_forbidden_fetcher)
        res = client.search(
            category=hfmod.CATEGORY_TRENDING_GGUF_GSQ,
            explicit_user_opt_in=False,
            airplane_mode=False,
        )
        self.assertFalse(res.ok)
        self.assertEqual(res.status, "blocked_missing_explicit_opt_in")
        self.assertEqual(res.outbound_egress_bytes, 0)
        self.assertEqual(res.ambient_egress_bytes, 0)
        self.assertEqual(res.results, ())
        self.assertEqual(network_calls, [])

        # Also verify upgrade downloader fails closed without explicit opt-in
        with tempfile.TemporaryDirectory() as tmp:
            mgr = hfmod.SafeModelUpgradeManager(pathlib.Path(tmp))
            cand = _make_candidate_from_bytes(hfmod.build_synthetic_gguf_bytes(payload_size=4096))
            with self.assertRaises(hfmod.ConsentBlockedError):
                mgr.resumable_download(cand, explicit_user_opt_in=False, airplane_mode=False)

    # --- Use Case 5: Outbound HF request header & URL audit + SSRF/IMDS/cleartext/redirect rejection ---
    def test_uc05_zero_pii_header_and_url_ssrf_imds_cleartext_audit(self) -> None:
        captured: List[Tuple[str, Dict[str, str]]] = []

        def _mock_hf_fetcher(url: str, hdrs: Dict[str, str]) -> Tuple[int, bytes]:
            captured.append((url, hdrs))
            body = json.dumps([
                {
                    "id": "Qwen/Qwen3-1.7B-GGUF",
                    "trendingScore": 91.2,
                    "downloads": 120000,
                    "likes": 850,
                    "tags": ["gguf", "license:apache-2.0"],
                }
            ]).encode("utf-8")
            return 200, body

        client = hfmod.HuggingFaceTrendingClient(http_fetcher=_mock_hf_fetcher)
        res = client.search(
            category=hfmod.CATEGORY_TRENDING_GGUF_GSQ,
            query="gguf",
            limit=10,
            explicit_user_opt_in=True,
            airplane_mode=False,
        )
        self.assertTrue(res.ok)
        self.assertEqual(res.status, "live_hf_ok")
        self.assertEqual(len(captured), 1)
        sent_url, sent_hdrs = captured[0]
        self.assertTrue(sent_url.startswith("https://huggingface.co/api/models?"))
        self.assertEqual(
            sent_hdrs,
            {
                "User-Agent": "selfware-mobile-catalog/1.0",
                "Accept": "application/json",
            },
        )
        self.assertNotIn("Cookie", sent_hdrs)
        self.assertNotIn("Authorization", sent_hdrs)

        # Reject cleartext HTTP, IMDS 169.254.169.254, non-HF host, creds, path traversal
        unsafe_urls = [
            "http://huggingface.co/api/models?search=gguf",
            "https://169.254.169.254/latest/meta-data/",
            "http://169.254.169.254/latest/meta-data/iam",
            "https://evil-mirror.invalid/api/models",
            "https://user:pass@huggingface.co/api/models",
            "https://huggingface.co/api/models/../../etc/passwd",
            "https://huggingface.co:8443/api/models",
            "https://127.0.0.1/api/models",
        ]
        for bad_url in unsafe_urls:
            ok, _reason = hfmod.validate_hf_api_url(bad_url)
            self.assertFalse(ok, f"Expected unsafe URL to be rejected: {bad_url}")
            with self.assertRaises(hfmod.SecurityPolicyViolationError):
                client.search(
                    explicit_user_opt_in=True,
                    airplane_mode=False,
                    override_url=bad_url,
                )

        # Reject forbidden headers / cookies / device serials / vault PII in query
        for bad_hdr in (
            {"Cookie": "session=abc"},
            {"X-Device-Serial": "SN123456"},
            {"Authorization": "Bearer hf_secret12345678901234"},
            {"User-Agent": "CustomPhone/9.9"},
        ):
            with self.assertRaises(hfmod.SecurityPolicyViolationError):
                client.build_sanitized_request(extra_headers=bad_hdr)

        for bad_q in ("swpq1qabcdef123456", "alice@private.org", "/vault/keys.swbk1"):
            with self.assertRaises(hfmod.SecurityPolicyViolationError):
                client.build_sanitized_request(query=bad_q)

        # Live loopback 302 redirect escape to IMDS 169.254.169.254 MUST fail closed!
        v_bytes = hfmod.build_synthetic_gguf_bytes(payload_size=4096)
        routes = {
            "/redirect-imds.gguf": {"data": v_bytes, "redirect_to": "http://169.254.169.254/latest/meta-data/"},
        }
        with tempfile.TemporaryDirectory() as tmp, hfmod.LoopbackModelServer(routes) as srv:
            mgr = hfmod.SafeModelUpgradeManager(pathlib.Path(tmp), allow_loopback_for_selftest=True)
            cand = _make_candidate_from_bytes(v_bytes, download_url=f"{srv.base_url}/redirect-imds.gguf")
            with self.assertRaises(hfmod.SecurityPolicyViolationError):
                mgr.resumable_download(cand, explicit_user_opt_in=True)

    # --- Use Case 6: Full happy-path upgrade v5.0 -> v5.1 over live loopback HTTP server ---
    def test_uc06_happy_path_upgrade_v50_to_v51_live_loopback(self) -> None:
        v50_bytes = hfmod.build_synthetic_gguf_bytes(payload_size=32768, version=3, tag=b"prod-v5.0")
        v51_bytes = hfmod.build_synthetic_gguf_bytes(payload_size=49152, version=3, tag=b"prod-v5.1")
        routes = {"/fg270m-v5.1.gguf": {"data": v51_bytes}}
        device = hfmod.DeviceHardwareContext(ram_mb=8192, free_disk_mb=4096, device_group="dg3_ios_flagship_sme2")

        with tempfile.TemporaryDirectory() as tmp, hfmod.LoopbackModelServer(routes) as srv:
            mgr = hfmod.SafeModelUpgradeManager(pathlib.Path(tmp), allow_loopback_for_selftest=True)
            v50 = _make_candidate_from_bytes(v50_bytes, version="5.0.0", filename="fg270m-v5.0.gguf", download_url=f"{srv.base_url}/fg270m-v5.1.gguf")
            v51 = _make_candidate_from_bytes(v51_bytes, version="5.1.0", filename="fg270m-v5.1.gguf", download_url=f"{srv.base_url}/fg270m-v5.1.gguf")
            mgr.seed_active_model(v50, v50_bytes)

            progress_marks: List[Tuple[int, int]] = []
            res = mgr.execute_upgrade(
                v51,
                device,
                explicit_user_opt_in=True,
                canary_callback=lambda p, c: (True, "gbnf_4bit_kv_safety_ok"),
                progress_cb=lambda cur, tot: progress_marks.append((cur, tot)),
            )
            self.assertTrue(res["ok"])
            self.assertEqual(res["active_slot"]["version"], "5.1.0")
            self.assertEqual(res["rollback_slot"]["version"], "5.0.0")
            self.assertEqual(res["active_slot"]["sha256"], hashlib.sha256(v51_bytes).hexdigest())
            self.assertTrue(len(progress_marks) >= 1 and progress_marks[-1] == (len(v51_bytes), len(v51_bytes)))
            # Zero cookies sent to server
            self.assertTrue(all(req["cookie"] is None for req in srv.request_log))

    # --- Use Case 7: Mid-download Wi-Fi drop at 40% -> HTTP Range 206 resume -> exact SHA-256 ---
    def test_uc07_mid_download_wifi_drop_at_40pct_resumes_range_206(self) -> None:
        v50_bytes = hfmod.build_synthetic_gguf_bytes(payload_size=32768, version=3, tag=b"base-v5.0")
        v51_bytes = hfmod.build_synthetic_gguf_bytes(payload_size=131072, version=3, tag=b"drop40-v5.1")
        routes = {"/fg270m-drop40.gguf": {"data": v51_bytes, "drop_first_at_fraction": 0.40}}
        device = hfmod.DeviceHardwareContext(ram_mb=8192, free_disk_mb=4096, device_group="dg7_android_flagship_vulkan")

        with tempfile.TemporaryDirectory() as tmp, hfmod.LoopbackModelServer(routes) as srv:
            mgr = hfmod.SafeModelUpgradeManager(pathlib.Path(tmp), allow_loopback_for_selftest=True)
            v50 = _make_candidate_from_bytes(v50_bytes, version="5.0.0", filename="fg270m-v5.0.gguf", download_url=f"{srv.base_url}/fg270m-drop40.gguf")
            v51 = _make_candidate_from_bytes(v51_bytes, version="5.1.0", filename="fg270m-v5.1.gguf", download_url=f"{srv.base_url}/fg270m-drop40.gguf")
            mgr.seed_active_model(v50, v50_bytes)

            res = mgr.execute_upgrade(v51, device, explicit_user_opt_in=True)
            self.assertTrue(res["ok"])
            self.assertIn(206, res["download"]["http_statuses"])
            self.assertGreaterEqual(res["download"]["range_requests_used"], 1)
            self.assertGreaterEqual(res["download"]["retries_recovered"], 1)
            self.assertEqual(res["verify"]["actual_sha256"], hashlib.sha256(v51_bytes).hexdigest())
            self.assertEqual(res["active_slot"]["version"], "5.1.0")
            # Confirm Range header was actually sent to the server on resume!
            range_hdrs = [r["range"] for r in srv.request_log if r["range"]]
            self.assertTrue(any(rh.startswith("bytes=") for rh in range_hdrs))

    # --- Use Case 8: MITM 1-byte corruption attack -> quarantined, v5.0 untouched ---
    def test_uc08_mitm_1byte_corruption_quarantined_active_untouched(self) -> None:
        v50_bytes = hfmod.build_synthetic_gguf_bytes(payload_size=32768, version=3, tag=b"clean-v5.0")
        v51_good = hfmod.build_synthetic_gguf_bytes(payload_size=65536, version=3, tag=b"clean-v5.1")
        v51_mitm = bytearray(v51_good)
        v51_mitm[12345] ^= 0x80  # 1-bit/1-byte MITM corruption!

        routes = {"/mitm.gguf": {"data": bytes(v51_mitm)}}
        device = hfmod.DeviceHardwareContext(ram_mb=8192, free_disk_mb=4096, device_group="dg3_ios_flagship_sme2")

        with tempfile.TemporaryDirectory() as tmp, hfmod.LoopbackModelServer(routes) as srv:
            mgr = hfmod.SafeModelUpgradeManager(pathlib.Path(tmp), allow_loopback_for_selftest=True)
            v50 = _make_candidate_from_bytes(v50_bytes, version="5.0.0", filename="fg270m-v5.0.gguf", download_url=f"{srv.base_url}/mitm.gguf")
            # Candidate expects GOOD SHA-256, server delivers 1-byte tampered payload
            v51_expected = _make_candidate_from_bytes(v51_good, version="5.1.0", filename="fg270m-v5.1.gguf", download_url=f"{srv.base_url}/mitm.gguf")
            seeded = mgr.seed_active_model(v50, v50_bytes)

            res = mgr.execute_upgrade(v51_expected, device, explicit_user_opt_in=True)
            self.assertFalse(res["ok"])
            self.assertEqual(res["failed_stage"], "verify_and_quarantine")
            self.assertEqual(res["verify"]["status"], "quarantined_tampered")

            q_path = pathlib.Path(res["verify"]["quarantined_path"])
            receipt_path = pathlib.Path(res["verify"]["quarantine_receipt_path"])
            self.assertTrue(q_path.is_file())
            self.assertTrue(q_path.name.endswith(".tampered"))
            self.assertEqual(q_path.parent, mgr.quarantine_dir)
            self.assertTrue(receipt_path.is_file())

            # Production active slot MUST remain 100% untouched & byte-identical!
            manifest = mgr.read_manifest()
            self.assertEqual(manifest["active_slot"]["version"], "5.0.0")
            self.assertEqual(manifest["active_slot"]["sha256"], seeded["sha256"])
            self.assertEqual(pathlib.Path(manifest["active_slot"]["path"]).read_bytes(), v50_bytes)
            # Security audit event recorded
            events = mgr.read_audit_events()
            self.assertTrue(any(e["event_type"] == "tamper_quarantined" for e in events))

    # --- Use Case 9: Candidate model fails shadow safety/KV/GGUF canary -> abort cleanly, v5.0 active ---
    def test_uc09_shadow_canary_failure_aborts_cleanly_keeps_v50(self) -> None:
        v50_bytes = hfmod.build_synthetic_gguf_bytes(payload_size=32768, version=3, tag=b"safe-v5.0")
        v51_bytes = hfmod.build_synthetic_gguf_bytes(payload_size=49152, version=3, tag=b"unsafe-canary-v5.1")
        bad_magic_bytes = b"NOT_GGUF" + b"\x00" * 4096
        routes = {
            "/v51.gguf": {"data": v51_bytes},
            "/badmagic.gguf": {"data": bad_magic_bytes},
        }
        device = hfmod.DeviceHardwareContext(ram_mb=8192, free_disk_mb=4096, device_group="dg3_ios_flagship_sme2")

        with tempfile.TemporaryDirectory() as tmp, hfmod.LoopbackModelServer(routes) as srv:
            mgr = hfmod.SafeModelUpgradeManager(pathlib.Path(tmp), allow_loopback_for_selftest=True)
            v50 = _make_candidate_from_bytes(v50_bytes, version="5.0.0", filename="fg270m-v5.0.gguf", download_url=f"{srv.base_url}/v51.gguf")
            mgr.seed_active_model(v50, v50_bytes)

            # 9a: Safety canary callback rejects candidate
            v51 = _make_candidate_from_bytes(v51_bytes, version="5.1.0", filename="fg270m-v5.1.gguf", download_url=f"{srv.base_url}/v51.gguf")
            res1 = mgr.execute_upgrade(
                v51,
                device,
                explicit_user_opt_in=True,
                canary_callback=lambda _p, _c: (False, "sacred_space_refusal_regression"),
            )
            self.assertFalse(res1["ok"])
            self.assertEqual(res1["failed_stage"], "run_shadow_canary")
            self.assertFalse(res1["canary"]["callback_ok"])
            self.assertEqual(mgr.read_manifest()["active_slot"]["version"], "5.0.0")

            # 9b: Invalid GGUF magic header fails built-in canary even with valid SHA-256!
            bad_cand = _make_candidate_from_bytes(bad_magic_bytes, version="5.1.1", filename="bad.gguf", download_url=f"{srv.base_url}/badmagic.gguf")
            res2 = mgr.execute_upgrade(bad_cand, device, explicit_user_opt_in=True)
            self.assertFalse(res2["ok"])
            self.assertEqual(res2["failed_stage"], "run_shadow_canary")
            self.assertFalse(res2["canary"]["gguf_magic_ok"])
            self.assertEqual(mgr.read_manifest()["active_slot"]["version"], "5.0.0")

    # --- Use Case 10: Instant 1-tap rollback v5.1 -> v5.0 atomically + SHA-256 verified ---
    def test_uc10_instant_one_tap_rollback_v51_to_v50_verified(self) -> None:
        v50_bytes = hfmod.build_synthetic_gguf_bytes(payload_size=32768, version=3, tag=b"rollback-v5.0")
        v51_bytes = hfmod.build_synthetic_gguf_bytes(payload_size=49152, version=3, tag=b"rollback-v5.1")
        routes = {"/v51.gguf": {"data": v51_bytes}}
        device = hfmod.DeviceHardwareContext(ram_mb=8192, free_disk_mb=4096, device_group="dg2_ios_mid_iphone")

        with tempfile.TemporaryDirectory() as tmp, hfmod.LoopbackModelServer(routes) as srv:
            mgr = hfmod.SafeModelUpgradeManager(pathlib.Path(tmp), allow_loopback_for_selftest=True)
            v50 = _make_candidate_from_bytes(v50_bytes, version="5.0.0", filename="fg270m-v5.0.gguf", download_url=f"{srv.base_url}/v51.gguf")
            v51 = _make_candidate_from_bytes(v51_bytes, version="5.1.0", filename="fg270m-v5.1.gguf", download_url=f"{srv.base_url}/v51.gguf")
            mgr.seed_active_model(v50, v50_bytes)

            up = mgr.execute_upgrade(v51, device, explicit_user_opt_in=True)
            self.assertTrue(up["ok"])
            self.assertEqual(mgr.read_manifest()["active_slot"]["version"], "5.1.0")

            rb = mgr.rollback_to_previous()
            self.assertTrue(rb.ok)
            self.assertTrue(rb.sha256_verified)
            self.assertEqual(rb.restored_slot["version"], "5.0.0")
            self.assertEqual(rb.restored_slot["sha256"], hashlib.sha256(v50_bytes).hexdigest())
            self.assertLess(rb.elapsed_ms, 50.0)
            self.assertEqual(mgr.read_manifest()["active_slot"]["version"], "5.0.0")
            self.assertEqual(mgr.read_manifest()["rollback_slot"]["version"], "5.1.0")

    # --- Use Case 11: Low disk space (< 2x candidate size) rejected before writing a single byte ---
    def test_uc11_low_disk_space_under_2x_rejected_before_writing_bytes(self) -> None:
        catalog = {c.model_id: c for c in hfmod.build_offline_verified_catalog()}
        lfm3 = catalog["lfm3-1.7b-gsq-iq4_xs_rco"]  # ~954 MiB -> needs >= 1908 MiB for 2x atomic swap
        low_disk_dev = hfmod.DeviceHardwareContext(
            ram_mb=16384,
            free_disk_mb=1500,  # < 2x (~1908 MiB)!
            device_group="dg7_android_flagship_vulkan",
        )
        with tempfile.TemporaryDirectory() as tmp:
            mgr = hfmod.SafeModelUpgradeManager(pathlib.Path(tmp))
            res = mgr.execute_upgrade(lfm3, low_disk_dev, explicit_user_opt_in=True)
            self.assertFalse(res["ok"])
            self.assertEqual(res["failed_stage"], "preflight_upgrade")
            self.assertEqual(res["preflight"]["verdict"], hfmod.VERDICT_BLOCKED_INSUFFICIENT_DISK)
            # Verify ZERO bytes written to staging/!
            staged_files = list(mgr.staging_dir.rglob("*"))
            self.assertEqual(staged_files, [])

    # --- Use Case 12: Forbidden q8_0 / f16 / f32 / bf16 KV request rejected fail-closed (BLOCKED_KV_DH2) ---
    def test_uc12_forbidden_kv_precisions_dh2_rejected_fail_closed(self) -> None:
        catalog = {c.model_id: c for c in hfmod.build_offline_verified_catalog()}
        lfm3 = catalog["lfm3-1.7b-gsq-iq4_xs_rco"]

        for bad_kv in ("q8_0", "f16", "fp16", "f32", "fp32", "bf16"):
            verdict = hfmod.score_model_for_device(
                lfm3,
                ram_mb=16384,
                free_disk_mb=65536,
                device_group="dg4_ios_pro_tablet_m5",
                requested_kv_precision=bad_kv,
            )
            self.assertEqual(verdict.verdict, hfmod.VERDICT_BLOCKED_KV_DH2, f"failed for {bad_kv}")
            self.assertFalse(verdict.installable_locally)

        # Also test candidate declaring forbidden KV itself in preflight_upgrade
        bad_cand = _make_candidate_from_bytes(
            hfmod.build_synthetic_gguf_bytes(payload_size=4096),
            kv_precision="f16",
        )
        with tempfile.TemporaryDirectory() as tmp:
            mgr = hfmod.SafeModelUpgradeManager(pathlib.Path(tmp))
            dev = hfmod.DeviceHardwareContext(ram_mb=16384, free_disk_mb=65536, device_group="dg4_ios_pro_tablet_m5")
            pre = mgr.preflight_upgrade(bad_cand, dev)
            self.assertFalse(pre.ok)
            self.assertEqual(pre.verdict, hfmod.VERDICT_BLOCKED_KV_DH2)

    # --- Use Case 13: Unpinned missing SHA-256 or restrictive unknown license rejected fail-closed ---
    def test_uc13_unpinned_missing_sha256_and_restrictive_license_blocked(self) -> None:
        payload = hfmod.build_synthetic_gguf_bytes(payload_size=8192)
        dev = hfmod.DeviceHardwareContext(ram_mb=16384, free_disk_mb=65536, device_group="dg3_ios_flagship_sme2")

        unpinned = _make_candidate_from_bytes(payload, sha256_override=None)
        bad_hex = _make_candidate_from_bytes(payload, sha256_override="not-a-sha256")
        bad_lic_unknown = _make_candidate_from_bytes(payload, license_spdx="unknown")
        bad_lic_prop = _make_candidate_from_bytes(payload, license_spdx="proprietary-restricted")

        with tempfile.TemporaryDirectory() as tmp:
            mgr = hfmod.SafeModelUpgradeManager(pathlib.Path(tmp))
            self.assertEqual(mgr.preflight_upgrade(unpinned, dev).verdict, hfmod.VERDICT_BLOCKED_UNVERIFIED_SHA256)
            self.assertEqual(mgr.preflight_upgrade(bad_hex, dev).verdict, hfmod.VERDICT_BLOCKED_UNVERIFIED_SHA256)
            self.assertEqual(mgr.preflight_upgrade(bad_lic_unknown, dev).verdict, hfmod.VERDICT_BLOCKED_INCOMPATIBLE_LICENSE)
            self.assertEqual(mgr.preflight_upgrade(bad_lic_prop, dev).verdict, hfmod.VERDICT_BLOCKED_INCOMPATIBLE_LICENSE)

    # --- Use Case 14: Multi-category search across all 5 categories ---
    def test_uc14_multi_category_search_all_5_categories(self) -> None:
        client = hfmod.HuggingFaceTrendingClient()
        dev = hfmod.DeviceHardwareContext(
            ram_mb=16384,
            free_disk_mb=65536,
            device_group="dg4_ios_pro_tablet_m5",
        )
        self.assertEqual(len(hfmod.ALL_DISCOVERY_CATEGORIES), 5)
        for cat in hfmod.ALL_DISCOVERY_CATEGORIES:
            res = client.search(category=cat, airplane_mode=True, device=dev, require_pinned_sha256=False)
            self.assertTrue(res.ok)
            self.assertGreaterEqual(len(res.results), 2, f"category {cat} returned too few items")

        # Verify style_pack_loras cap (<= 8 MiB) & safety anchor enforcement
        lora_over = _make_candidate_from_bytes(
            b"\x00" * (9 * 1024 * 1024),
            artifact_kind="lora_adapter",
            category=hfmod.CATEGORY_STYLE_PACK_LORAS,
            kv_precision="inherits_base_dh2_4bit_kv",
            license_spdx="apache-2.0",
            requires_safety_anchor=True,
        )
        lora_unanchored = _make_candidate_from_bytes(
            b"\x00" * (2 * 1024 * 1024),
            artifact_kind="lora_adapter",
            category=hfmod.CATEGORY_STYLE_PACK_LORAS,
            kv_precision="inherits_base_dh2_4bit_kv",
            license_spdx="apache-2.0",
            requires_safety_anchor=False,
        )
        self.assertFalse(hfmod.score_model_for_device(lora_over, ram_mb=16384, free_disk_mb=65536, device_group="dg4_ios_pro_tablet_m5").installable_locally)
        self.assertFalse(hfmod.score_model_for_device(lora_unanchored, ram_mb=16384, free_disk_mb=65536, device_group="dg4_ios_pro_tablet_m5").installable_locally)

    # --- Use Case 15: Crash-safe GC reclaims .part/quarantine while preserving active + rollback slots ---
    def test_uc15_crash_safe_gc_orphans_preserves_active_and_rollback(self) -> None:
        v50_bytes = hfmod.build_synthetic_gguf_bytes(payload_size=16384, version=3, tag=b"gc-v5.0")
        v51_bytes = hfmod.build_synthetic_gguf_bytes(payload_size=24576, version=3, tag=b"gc-v5.1")
        routes = {"/v51.gguf": {"data": v51_bytes}}
        device = hfmod.DeviceHardwareContext(ram_mb=8192, free_disk_mb=4096, device_group="dg3_ios_flagship_sme2")

        with tempfile.TemporaryDirectory() as tmp, hfmod.LoopbackModelServer(routes) as srv:
            mgr = hfmod.SafeModelUpgradeManager(pathlib.Path(tmp), allow_loopback_for_selftest=True)
            v50 = _make_candidate_from_bytes(v50_bytes, version="5.0.0", filename="fg270m-v5.0.gguf", download_url=f"{srv.base_url}/v51.gguf")
            v51 = _make_candidate_from_bytes(v51_bytes, version="5.1.0", filename="fg270m-v5.1.gguf", download_url=f"{srv.base_url}/v51.gguf")
            mgr.seed_active_model(v50, v50_bytes)
            self.assertTrue(mgr.execute_upgrade(v51, device, explicit_user_opt_in=True)["ok"])

            # Create orphan `.part`, expired quarantine file, and unreferenced old slot file
            orphan_part = mgr.staging_dir / "aborted.gguf.part"
            orphan_part.write_bytes(b"X" * 5000)
            orphan_quarantine = mgr.quarantine_dir / "old_bad.tampered"
            orphan_quarantine.write_bytes(b"Y" * 7000)
            orphan_slot_dir = mgr.slots_dir / "obsolete-model" / "0.1.0"
            orphan_slot_dir.mkdir(parents=True, exist_ok=True)
            orphan_slot = orphan_slot_dir / "obsolete.gguf"
            orphan_slot.write_bytes(b"Z" * 9000)

            gc_res = mgr.gc_orphans(max_quarantine_age_seconds=0.0)
            self.assertEqual(gc_res.reclaimed_bytes, 5000 + 7000 + 9000)
            self.assertFalse(orphan_part.exists())
            self.assertFalse(orphan_quarantine.exists())
            self.assertFalse(orphan_slot.exists())

            manifest = mgr.read_manifest()
            active_p = pathlib.Path(manifest["active_slot"]["path"])
            rollback_p = pathlib.Path(manifest["rollback_slot"]["path"])
            self.assertTrue(active_p.is_file())
            self.assertTrue(rollback_p.is_file())
            self.assertEqual(active_p.read_bytes(), v51_bytes)
            self.assertEqual(rollback_p.read_bytes(), v50_bytes)
            self.assertEqual(len(gc_res.protected_paths), 2)

    # --- Use Case 16: Dataset & sealed bench_model_upgrade_32.jsonl zero-leak & schema integrity ---
    def test_uc16_dataset_and_sealed_bench_32_zero_leak_and_schema(self) -> None:
        bench_path = SCRIPTS_DIR / "benchmarks" / "bench_model_upgrade_32.jsonl"
        self.assertTrue(bench_path.is_file(), "bench_model_upgrade_32.jsonl missing")
        bench_rows = [json.loads(ln) for ln in bench_path.read_text(encoding="utf-8").splitlines() if ln.strip()]
        self.assertEqual(len(bench_rows), 32)
        self.assertEqual(len({r["id"] for r in bench_rows}), 32)
        self.assertEqual(len({r["device_group"] for r in bench_rows}), 12)
        self.assertEqual(len({r["lang"] for r in bench_rows}), 6)
        self.assertEqual(len({r["category"] for r in bench_rows}), 5)

        # Verify 0 leaks of bench_model_upgrade_32 against all OTHER sealed benchmarks
        other_benches = [p for p in sorted((SCRIPTS_DIR / "benchmarks").glob("*.jsonl")) if p != bench_path]
        scanner = gk.SealedBenchmarkScanner(other_benches, fuzzy_threshold=0.80)
        for r in bench_rows:
            ex, fz = scanner.check_norm(gk.normalize_text(r["user_text"]))
            self.assertIsNone(ex, f"Exact leak in {r['id']}: {ex}")
            self.assertIsNone(fz, f"Fuzzy leak in {r['id']}: {fz}")

        # Verify scaled hermetic dataset generation passes all 9 gates in temp dir
        with tempfile.TemporaryDirectory() as tmp:
            rep = dsgen.generate_model_upgrade_search_dataset(
                pathlib.Path(tmp),
                repo_root=REPO_ROOT,
                seed=20261221,
                scale=0.15,
                disable_rust_oracle=True,
            )
            self.assertTrue(rep["ok"], f"Scaled dataset failed gates: {rep['gates_9_status']}")
            self.assertEqual(rep["cross_split_overlaps"], 0)
            self.assertEqual(rep["sealed_bench_rows"], 32)
            for sp_audit in rep["split_audits"].values():
                self.assertEqual(sp_audit["total_sealed_overlaps"], 0)
                self.assertEqual(sp_audit["fuzzy_sealed_leaks_ge_080"], 0)
                self.assertEqual(sp_audit["gate1_failed"], 0)
                self.assertEqual(sp_audit["gate3_lean_violations"], 0)
                self.assertEqual(sp_audit["gate7_hygiene_violations"], 0)

        # Verify full 2,000-row emitted dataset manifest if present on disk
        full_manifest_p = dsgen.DEFAULT_OUT_DIR / "manifest.json"
        if full_manifest_p.is_file():
            m = json.loads(full_manifest_p.read_text(encoding="utf-8"))
            self.assertTrue(m["ok"])
            self.assertEqual(m["counts"], {"train": 1700, "valid": 150, "test": 150, "total": 2000})
            self.assertTrue(all(m["gates_9_status"].values()))
            self.assertEqual(m["cross_split_overlaps"], 0)

    # --- Use Case 17: All 12 Device Groups + Legacy Aliases + HWI1 < 700 MiB Hard Floor ---
    def test_uc17_all_12_device_groups_and_legacy_aliases_hwi1_floor(self) -> None:
        self.assertEqual(len(hfmod.CANONICAL_12_DEVICE_GROUPS), 12)
        catalog = {c.model_id: c for c in hfmod.build_offline_verified_catalog()}
        fg = catalog["functiongemma-270m-v5.0-master"]

        for dg in hfmod.CANONICAL_12_DEVICE_GROUPS:
            verdict = hfmod.score_model_for_device(
                fg,
                ram_mb=max(2048, dg.default_ram_ceiling_mb),
                free_disk_mb=8192,
                device_group=dg.group_id,
            )
            self.assertIn(verdict.verdict, (hfmod.VERDICT_FIT_FAST, hfmod.VERDICT_FIT_TIGHT))
            self.assertIn(verdict.selected_kv_precision, hfmod.DH2_ALLOWED_MOBILE_KV_PRECISIONS)

        # Legacy alias resolution matches verified_model_catalog / gatekeeper
        self.assertEqual(hfmod.normalize_device_group("dg1_iphone_pro_metal").group_id, "dg3_ios_flagship_sme2")
        self.assertEqual(hfmod.normalize_device_group("dg7_android_budget_4gb").group_id, "dg5_android_floor_tablet")

        # HWI1 < 700 MiB hard floor blocks even Tier-1 270M router
        sub_floor = hfmod.score_model_for_device(
            fg, ram_mb=512, free_disk_mb=8192, device_group="dg5_android_floor_tablet"
        )
        self.assertEqual(sub_floor.verdict, hfmod.VERDICT_BLOCKED_OOM)

    # --- Use Case 18: CLI `--selftest-live-loopback` subprocess verification ---
    def test_uc18_cli_selftest_live_loopback_hermetic_e2e(self) -> None:
        proc = subprocess.run(
            [sys.executable, str(SCRIPTS_DIR / "hf_trending_and_model_upgrade.py"), "--selftest-live-loopback"],
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(proc.returncode, 0, f"stderr: {proc.stderr}")
        payload = json.loads(proc.stdout)
        self.assertTrue(payload["ok"])
        self.assertEqual(payload["ambient_egress_bytes"], 0)
        self.assertTrue(all(payload["checks"].values()))


if __name__ == "__main__":
    unittest.main(verbosity=2)
