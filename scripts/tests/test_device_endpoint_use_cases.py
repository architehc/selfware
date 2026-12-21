#!/usr/bin/env python3
"""Hermetic Python 3.9+ stdlib unit & integration tests for Single-Perspective Device Endpoint Verification."""

from __future__ import annotations

import json
import sys
import tempfile
import unittest
from pathlib import Path

TESTS_DIR = Path(__file__).resolve().parent
SCRIPTS_DIR = TESTS_DIR.parent
REPO_ROOT = SCRIPTS_DIR.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import verify_device_endpoint_use_cases as cli  # noqa: E402
from synth_workflows.endpoint_verifier import (  # noqa: E402
    CANONICAL_25_SITUATIONS,
    VANTAGE_POINT,
    ClientHarnessEndpointObserver,
    EndpointRedirectBlockedError,
    FailClosedRedirectHandler,
    LoopbackDeviceEndpointServer,
    SituationReceipt,
    export_situation_catalog_json,
    validate_endpoint_url,
)
from synth_workflows.ontology import build_unified_ontology  # noqa: E402


class TestSinglePerspectiveDeviceEndpointVerification(unittest.TestCase):
    def test_catalog_covers_all_20_canonical_paths_and_valid_ontology_states(self) -> None:
        ont = build_unified_ontology(REPO_ROOT)
        valid_states = {s["id"] for s in ont["states"]}

        self.assertEqual(len(CANONICAL_25_SITUATIONS), 25)
        paths_seen = set()
        ids_seen = set()
        for spec in CANONICAL_25_SITUATIONS:
            self.assertNotIn(spec.situation_id, ids_seen)
            ids_seen.add(spec.situation_id)
            paths_seen.add(spec.canonical_path_id)
            self.assertIn(
                spec.ontology_state_id,
                valid_states,
                f"Situation {spec.situation_id} uses unknown ontology state {spec.ontology_state_id}",
            )

        expected_paths = {f"P{i:02d}" for i in range(1, 21)}
        self.assertEqual(paths_seen, expected_paths)

        # Exported JSON catalog matches live spec
        cat_path = REPO_ROOT / "scripts" / "synth_workflows" / "device_endpoint_scenarios.json"
        self.assertTrue(cat_path.is_file(), "Expected exported device_endpoint_scenarios.json")
        exported = json.loads(cat_path.read_text(encoding="utf-8"))
        self.assertEqual(exported["counts"]["total_situations"], 25)
        self.assertEqual(exported["counts"]["canonical_paths_covered"], 20)

    def test_all_25_situations_pass_live_over_real_loopback_sockets(self) -> None:
        observer = ClientHarnessEndpointObserver(REPO_ROOT)
        report = observer.run_all_loopback_situations()

        self.assertTrue(report["ok"], json.dumps(report["summary"], indent=2))
        self.assertEqual(report["vantage_point"], VANTAGE_POINT)
        self.assertEqual(report["trust_state"], "loopback_endpoint_verified")
        self.assertIs(report["simulated_peer"], True)
        self.assertEqual(report["summary"]["situations_total"], 25)
        self.assertEqual(report["summary"]["situations_passed"], 25)
        self.assertEqual(report["summary"]["situations_failed"], 0)
        self.assertEqual(report["summary"]["canonical_paths_covered"], 20)
        self.assertEqual(report["summary"]["cloud_egress_bytes"], 0)
        self.assertEqual(report["summary"]["secret_leaks_detected"], 0)

        for rec in report["receipts"]:
            self.assertTrue(rec["passed"], f"Failed receipt {rec['situation_id']}: {rec}")
            self.assertEqual(len(rec["receipt_sha256"]), 64)
            self.assertEqual(rec["secret_leaks_detected"], 0)
            self.assertGreater(len(rec["assertions"]), 0)

    def test_live_endpoint_mode_honestly_classifies_healthy_degraded_and_ssrf(self) -> None:
        observer = ClientHarnessEndpointObserver(REPO_ROOT)

        # 1. Healthy real loopback server -> live_endpoint_verified
        with LoopbackDeviceEndpointServer() as srv:
            ok_rep = observer.probe_live_device_endpoint(
                f"{srv.base_url}/v1",
                mesh_url=srv.base_url,
                expected_tls_fp=srv.state.lan_pin_hex,
            )
            self.assertTrue(ok_rep["ok"], ok_rep)
            self.assertEqual(ok_rep["trust_state"], "live_endpoint_verified")
            self.assertIs(ok_rep["simulated_peer"], False)
            self.assertEqual(ok_rep["summary"]["cloud_egress_bytes"], 0)

            # 2. Degraded endpoint (ngrok HTML interstitial on /v1/models) -> NOT live_endpoint_verified
            bad_rep = observer.probe_live_device_endpoint(f"{srv.base_url}/proxy/ngrok/v1")
            self.assertFalse(bad_rep["ok"])
            self.assertNotEqual(bad_rep["trust_state"], "live_endpoint_verified")
            self.assertTrue(bad_rep["receipts"][0]["observed"]["models_is_html_interstitial"])

        # 3. IMDS SSRF target fails closed before network I/O
        ssrf_rep = observer.probe_live_device_endpoint("http://169.254.169.254/latest/meta-data/")
        self.assertFalse(ssrf_rep["ok"])
        self.assertEqual(ssrf_rep["trust_state"], "live_endpoint_failed")
        self.assertEqual(ssrf_rep["summary"]["cloud_egress_bytes"], 0)

    def test_ssrf_url_validator_and_redirect_handler_hardening(self) -> None:
        import socket
        import urllib.request

        # 1. Scheme, userinfo, backslash, control/whitespace, query/fragment, empty host, :0 port
        for malformed in (
            "",
            "ftp://127.0.0.1:8787/v1",
            "file:///etc/passwd",
            "gopher://127.0.0.1:70/_",
            "javascript:alert(1)",
            "http://user:pass@127.0.0.1:8787/v1",
            "https://token@127.0.0.1:8787/v1",
            "http://127.0.0.1:8787\\@evil.example/v1",
            "http://127.0.0.1:8787/v1\r\nX-Injected: 1",
            "http://127.0.0.1:8787/v1 ",
            "http://127.0.0.1:8787/v1#frag",
            "http://127.0.0.1:8787/v1?foo=bar",
            "http:///v1",
            "http://127.0.0.1:0/v1",
            "http://[::1]:0/v1",
            "http://127.0.0.1:/v1",
            "https://[fe80::1%25lo0]:8443/v1",
        ):
            res = validate_endpoint_url(malformed, allow_remote=True)
            self.assertFalse(res["ok"], f"Expected malformed URL to be rejected: {malformed!r}")

        # 2. Loopback-only default (allow_remote=False): ONLY 127.0.0.1, ::1, localhost
        loopback_dns = lambda host, port, *_a: [(socket.AF_INET, socket.SOCK_STREAM, 6, "", ("127.0.0.1", port))]
        for good_loop in (
            "http://127.0.0.1:8787/v1",
            "http://[::1]:8787/v1",
            "http://localhost:8787/v1",
            "https://127.0.0.1:8443/v1",
        ):
            ok_res = validate_endpoint_url(good_loop, allow_remote=False, dns_resolver=loopback_dns)
            self.assertTrue(ok_res["ok"], f"Expected strict loopback to pass: {good_loop!r} -> {ok_res}")

        for non_strict_in_default in (
            "https://192.168.1.42:8443/v1",
            "https://example.com/v1",
            "http://127.0.0.2:8787/v1",
            "http://[::ffff:127.0.0.1]:8787/v1",
        ):
            self.assertFalse(
                validate_endpoint_url(non_strict_in_default, allow_remote=False)["ok"],
                f"Expected allow_remote=False to block {non_strict_in_default!r}",
            )

        # 3. Remote mode (allow_remote=True): blocks cleartext HTTP + all IMDS/special/IPv4-mapped ranges
        for blocked_remote in (
            "http://192.168.1.42:8443/v1",
            "http://example.com/v1",
            "https://169.254.169.254/latest/meta-data/",
            "https://169.254.0.1/v1",
            "https://[fe80::1]:8443/v1",
            "https://100.100.100.200/latest/meta-data/",
            "https://[fd00:ec2::254]/latest/meta-data/",
            "https://0.0.0.0:8443/v1",
            "https://0.1.2.3:8443/v1",
            "https://[::]:8443/v1",
            "https://224.0.0.1:8443/v1",
            "https://[ff02::1]:8443/v1",
            "https://255.255.255.255:8443/v1",
            "https://240.0.0.1:8443/v1",
            "https://[::ffff:169.254.169.254]/v1",
            "https://[::ffff:100.100.100.200]/v1",
            "https://[::ffff:0.0.0.0]/v1",
            "https://[::ffff:127.0.0.1]/v1",
            "https://[::ffff:255.255.255.255]/v1",
            "https://[::ffff:224.0.0.1]/v1",
            "https://[64:ff9b::a9fe:a9fe]/v1",
            "https://2852039166/v1",
            "https://0251.0376.0251.0376/v1",
        ):
            res_b = validate_endpoint_url(blocked_remote, allow_remote=True)
            self.assertFalse(res_b["ok"], f"Expected allow_remote=True to block {blocked_remote!r}: {res_b}")

        # 4. Multi-record DNS resolution rejects if ANY resolved IP is in a blocked range (including DNS rebind to loopback)
        for bad_resolved_ip in (
            "169.254.169.254",
            "100.100.100.200",
            "fd00:ec2::254",
            "fe80::1",
            "0.0.0.0",
            "::ffff:169.254.169.254",
            "127.0.0.1",
            "::1",
        ):
            fam = socket.AF_INET6 if ":" in bad_resolved_ip else socket.AF_INET
            rebind_dns = lambda _h, port, *_a, _ip=bad_resolved_ip, _f=fam: [
                (socket.AF_INET, socket.SOCK_STREAM, 6, "", ("93.184.216.34", port)),
                (_f, socket.SOCK_STREAM, 6, "", (_ip, port)),
            ]
            rebind_res = validate_endpoint_url(
                "https://rebind.peer.example:8443/v1",
                allow_remote=True,
                dns_resolver=rebind_dns,
            )
            self.assertFalse(rebind_res["ok"], f"Expected multi-record DNS block for {bad_resolved_ip}")

        # Clean HTTPS LAN and public endpoints pass validation when allow_remote=True
        clean_dns = lambda _h, port, *_a: [(socket.AF_INET, socket.SOCK_STREAM, 6, "", ("93.184.216.34", port))]
        self.assertTrue(validate_endpoint_url("https://192.168.1.42:8443/v1", allow_remote=True)["ok"])
        self.assertTrue(
            validate_endpoint_url("https://gpu.peer.example:8443/v1", allow_remote=True, dns_resolver=clean_dns)["ok"]
        )

        # 5. FailClosedRedirectHandler raises EndpointRedirectBlockedError on 301/302/303/307/308
        handler = FailClosedRedirectHandler()
        req = urllib.request.Request("https://gpu.peer.example:8443/v1/models")
        for code in (301, 302, 303, 307, 308):
            method = getattr(handler, f"http_error_{code}")
            with self.assertRaises(EndpointRedirectBlockedError) as ctx:
                method(req, None, code, "Moved", {"Location": "http://169.254.169.254/"})
            self.assertEqual(ctx.exception.code, code)

        # 6. Live endpoint probe fails closed on HTTP 302 redirect, bad mesh_url, and redacts userinfo leaks
        observer = ClientHarnessEndpointObserver(REPO_ROOT)
        with LoopbackDeviceEndpointServer() as srv:
            redir_rep = observer.probe_live_device_endpoint(f"{srv.base_url}/proxy/captive/v1")
            self.assertFalse(redir_rep["ok"])
            self.assertEqual(redir_rep["trust_state"], "live_endpoint_failed")

            bad_mesh_rep = observer.probe_live_device_endpoint(
                f"{srv.base_url}/v1",
                mesh_url="http://169.254.169.254",
            )
            self.assertFalse(bad_mesh_rep["ok"])
            self.assertEqual(bad_mesh_rep["trust_state"], "live_endpoint_failed")

        cred_rep = observer.probe_live_device_endpoint("https://admin:supersecret@127.0.0.1:8443/v1")
        self.assertFalse(cred_rep["ok"])
        self.assertEqual(cred_rep["summary"]["secret_leaks_detected"], 0)
        self.assertNotIn("supersecret", json.dumps(cred_rep))

    def test_receipt_fails_closed_on_secret_leak(self) -> None:
        leaky = SituationReceipt(
            situation_id="NEG_SECRET",
            canonical_path_id="P16",
            ontology_state_id="W_REPORT_PII_SCRUB_DRAFT",
            ieee1044_layer="recovery",
            title="Negative secret leak probe",
            vantage_point=VANTAGE_POINT,
            mode="loopback-harness",
            simulated_peer=True,
            trust_state="loopback_endpoint_verified",
            passed=True,
            latency_ms=1.0,
            cloud_egress_bytes=0,
            observed={"raw": "leaked sk-proj-1234567890abcdef1234"},
            assertions=[{"name": "dummy", "passed": True, "detail": ""}],
            secret_leaks_detected=0,
        ).finalize()
        self.assertFalse(leaky.passed)
        self.assertGreater(leaky.secret_leaks_detected, 0)

    def test_cli_writes_artifacts_and_exports_catalog(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            out_dir = Path(td) / "verify_out"
            cat_out = Path(td) / "cat.json"
            self.assertEqual(cli.main(["--export-catalog", str(cat_out)]), 0)
            self.assertTrue(cat_out.is_file())
            self.assertEqual(
                cli.main(["--mode", "loopback-harness", "--situations", "S03_http_206_part_meta_sha256_resume,S11_mesh_lan_pair_host_isolation_and_qr", "--out-dir", str(out_dir)]),
                0,
            )
            self.assertTrue((out_dir / "verification_receipts.json").is_file())
            self.assertTrue((out_dir / "verification_report.md").is_file())
            rep = json.loads((out_dir / "verification_receipts.json").read_text(encoding="utf-8"))
            self.assertTrue(rep["ok"])
            self.assertEqual(rep["summary"]["situations_passed"], 2)


if __name__ == "__main__":
    unittest.main()
