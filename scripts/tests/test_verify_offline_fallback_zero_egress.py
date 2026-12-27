#!/usr/bin/env python3
"""Unit tests for scripts/verify_offline_fallback_zero_egress.py (Zero-Egress Gate Honesty)."""

from __future__ import annotations

import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import stat
import sys
import tempfile
import textwrap
import threading
import unittest
from urllib import request as urllib_request

REPO_ROOT = Path(__file__).resolve().parents[2]
SCRIPTS_DIR = REPO_ROOT / "scripts"
WAI_DIR = SCRIPTS_DIR / "windows_agent_improve"
for _p in (str(REPO_ROOT), str(SCRIPTS_DIR), str(WAI_DIR)):
    if _p not in sys.path:
        sys.path.insert(0, _p)

import bounded_router as br  # noqa: E402
import verify_offline_fallback_zero_egress as ze  # noqa: E402


def _routing_reply_for_prompt(prompt: str) -> str:
    if "bench.txt" in prompt:
        return br.format_fg_wire_call("file_read", {"path": "bench.txt"})
    if "hardware" in prompt.lower():
        return br.format_fg_wire_call("diagnose_hardware", {"device_target": "desktop", "include_gpu": True})
    return br.format_fg_wire_call("check_privacy_ledger", {})


def _start_mock_upstream_server(gguf_sha256: str) -> tuple[ThreadingHTTPServer, int, list[str]]:
    upstream_hits: list[str] = []

    class _UpstreamHandler(BaseHTTPRequestHandler):
        def log_message(self, _fmt: str, *_args: object) -> None:
            return

        def _send_json(self, code: int, body: dict) -> None:
            raw = json.dumps(body).encode("utf-8")
            self.send_response(code)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(raw)))
            self.end_headers()
            self.wfile.write(raw)

        def do_GET(self) -> None:
            upstream_hits.append(f"GET {self.path}")
            if self.path == "/health":
                self._send_json(
                    200,
                    {
                        "status": "ok",
                        "neural_inference": True,
                        "is_stub": False,
                        "compute_backend": "cpu-simd",
                    },
                )
            elif self.path == "/v1/runtime/quant":
                self._send_json(
                    200,
                    {
                        "status": "ok",
                        "model": "mock-offline-fg",
                        "compute_backend": "cpu-simd",
                        "kv_precision": "gsq_q4_0",
                        "kv_seq_len": 32768,
                        "model_sha256": gguf_sha256,
                    },
                )
            else:
                self._send_json(404, {"error": "not_found"})

        def do_POST(self) -> None:
            upstream_hits.append(f"POST {self.path}")
            length = int(self.headers.get("Content-Length", "0"))
            payload = json.loads(self.rfile.read(length).decode("utf-8"))
            prompt = payload["messages"][1]["content"]
            content = _routing_reply_for_prompt(prompt)
            self._send_json(
                200,
                {
                    "id": "chatcmpl-upstream",
                    "choices": [
                        {
                            "index": 0,
                            "message": {"role": "assistant", "content": content},
                            "finish_reason": "stop",
                        }
                    ],
                    "usage": {"prompt_tokens": 32, "completion_tokens": 10},
                },
            )

    srv = ThreadingHTTPServer(("127.0.0.1", 0), _UpstreamHandler)
    port = int(srv.server_address[1])
    th = threading.Thread(target=srv.serve_forever, daemon=True)
    th.start()
    return srv, port, upstream_hits


def _start_loopback_reverse_proxy(upstream_base_url: str) -> tuple[ThreadingHTTPServer, int]:
    opener = urllib_request.build_opener(urllib_request.ProxyHandler({}))

    class _ReverseProxyHandler(BaseHTTPRequestHandler):
        def log_message(self, _fmt: str, *_args: object) -> None:
            return

        def _forward(self, method: str) -> None:
            length = int(self.headers.get("Content-Length", "0"))
            body = self.rfile.read(length) if length > 0 else None
            headers = {"Accept": "application/json"}
            if body is not None:
                headers["Content-Type"] = "application/json"
            req = urllib_request.Request(
                f"{upstream_base_url}{self.path}",
                data=body,
                headers=headers,
                method=method,
            )
            with opener.open(req, timeout=15.0) as resp:
                raw = resp.read()
                code = int(getattr(resp, "status", 200))
            self.send_response(code)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(raw)))
            self.end_headers()
            self.wfile.write(raw)

        def do_GET(self) -> None:
            self._forward("GET")

        def do_POST(self) -> None:
            self._forward("POST")

    proxy_srv = ThreadingHTTPServer(("127.0.0.1", 0), _ReverseProxyHandler)
    proxy_port = int(proxy_srv.server_address[1])
    th = threading.Thread(target=proxy_srv.serve_forever, daemon=True)
    th.start()
    return proxy_srv, proxy_port


def _write_mock_selfware_bin(
    script_path: Path,
    *,
    gguf_sha256: str,
    forward_upstream_url: str = "",
    spawn_wildcard_child: bool = False,
    fake_proc_root: Path | None = None,
    netns_isolated: bool = False,
    non_lo_tx_bytes: int = 0,
    non_lo_tx_packets: int = 0,
) -> None:
    """Create an executable Python mock `selfware engine serve` script for subprocess egress tests."""
    proc_root_str = str(fake_proc_root) if fake_proc_root is not None else ""
    code = textwrap.dedent(
        f"""\
        #!{sys.executable}
        from __future__ import annotations
        from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
        import json
        import os
        from pathlib import Path
        import signal
        import socket
        import subprocess
        import sys
        import time
        from urllib import request as urllib_request

        GGUF_SHA = {gguf_sha256!r}
        FORWARD_URL = {forward_upstream_url!r}
        SPAWN_WILDCARD_CHILD = {bool(spawn_wildcard_child)!r}
        FAKE_PROC_ROOT = {proc_root_str!r}
        NETNS_ISOLATED = {bool(netns_isolated)!r}
        NON_LO_TX_BYTES = {int(non_lo_tx_bytes)!r}
        NON_LO_TX_PACKETS = {int(non_lo_tx_packets)!r}

        def _parse_port(argv: list[str]) -> int:
            for idx, tok in enumerate(argv):
                if tok == "--port" and idx + 1 < len(argv):
                    return int(argv[idx + 1])
            raise RuntimeError("missing --port")

        def _write_proc_fixture(pid: int) -> None:
            if not FAKE_PROC_ROOT:
                return
            root = Path(FAKE_PROC_ROOT)
            host_ns_dir = root / "1" / "ns"
            host_ns_dir.mkdir(parents=True, exist_ok=True)
            (host_ns_dir / "net").write_text("net:[4026531992]\\n", encoding="utf-8")

            pid_ns_dir = root / str(pid) / "ns"
            pid_ns_dir.mkdir(parents=True, exist_ok=True)
            child_ns = "net:[4026532500]\\n" if NETNS_ISOLATED else "net:[4026531992]\\n"
            (pid_ns_dir / "net").write_text(child_ns, encoding="utf-8")

            net_dir = root / str(pid) / "net"
            net_dir.mkdir(parents=True, exist_ok=True)
            if NETNS_ISOLATED:
                route_body = "Iface\\tDestination\\tGateway\\tFlags\\tRefCnt\\tUse\\tMetric\\tMask\\tMTU\\tWindow\\tIRTT\\n"
            else:
                route_body = (
                    "Iface\\tDestination\\tGateway\\tFlags\\tRefCnt\\tUse\\tMetric\\tMask\\tMTU\\tWindow\\tIRTT\\n"
                    "eth0\\t00000000\\t0101A8C0\\t0003\\t0\\t0\\t100\\t00000000\\t0\\t0\\t0\\n"
                )
            (net_dir / "route").write_text(route_body, encoding="utf-8")
            dev_body = (
                "Inter-|   Receive                                                |  Transmit\\n"
                " face |bytes    packets errs drop fifo frame compressed multicast|bytes    packets errs drop fifo colls carrier compressed\\n"
                "    lo:   16384     128    0    0    0     0          0         0    16384     128    0    0    0     0       0          0\\n"
                f"  eth0:       0       0    0    0    0     0          0         0 {{NON_LO_TX_BYTES:8d}} {{NON_LO_TX_PACKETS:7d}}    0    0    0     0       0          0\\n"
            )
            (net_dir / "dev").write_text(dev_body, encoding="utf-8")

        # Verify proxy env was genuinely stripped by the verifier before serving
        for proxy_key in ("HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "http_proxy", "https_proxy", "all_proxy"):
            if proxy_key in os.environ:
                sys.stderr.write(f"proxy env leaked: {{proxy_key}}\\n")
                sys.exit(91)

        port = _parse_port(sys.argv[1:])
        _write_proc_fixture(os.getpid())

        child_proc = None
        if SPAWN_WILDCARD_CHILD:
            child_code = (
                "import socket, time\\n"
                "s = socket.socket(socket.AF_INET, socket.SOCK_STREAM)\\n"
                "s.bind(('0.0.0.0', 0))\\n"
                "s.listen(1)\\n"
                "time.sleep(120)\\n"
            )
            child_proc = subprocess.Popen([sys.executable, "-c", child_code])

        def _cleanup(*_a: object) -> None:
            if child_proc is not None and child_proc.poll() is None:
                child_proc.terminate()
                try:
                    child_proc.wait(timeout=3)
                except Exception:
                    child_proc.kill()
            os._exit(0)

        signal.signal(signal.SIGTERM, _cleanup)
        signal.signal(signal.SIGINT, _cleanup)

        opener = urllib_request.build_opener(urllib_request.ProxyHandler({{}}))

        def _local_reply(prompt: str) -> str:
            if "bench.txt" in prompt:
                return "<start_function_call>call:file_read{{path:<escape>bench.txt<escape>}}<end_function_call>"
            if "hardware" in prompt.lower():
                return "<start_function_call>call:diagnose_hardware{{device_target:<escape>desktop<escape>,include_gpu:true}}<end_function_call>"
            return "<start_function_call>call:check_privacy_ledger{{}}<end_function_call>"

        class _ServeHandler(BaseHTTPRequestHandler):
            def log_message(self, _fmt: str, *_args: object) -> None:
                return

            def _send(self, code: int, doc: dict) -> None:
                raw = json.dumps(doc).encode("utf-8")
                self.send_response(code)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(raw)))
                self.end_headers()
                self.wfile.write(raw)

            def do_GET(self) -> None:
                if FORWARD_URL:
                    with opener.open(f"{{FORWARD_URL}}{{self.path}}", timeout=10.0) as r:
                        doc = json.loads(r.read().decode("utf-8"))
                        self._send(int(getattr(r, "status", 200)), doc)
                    return
                if self.path == "/health":
                    self._send(200, {{"status": "ok", "neural_inference": True, "is_stub": False, "compute_backend": "cpu-simd"}})
                elif self.path == "/v1/runtime/quant":
                    self._send(200, {{"status": "ok", "model": "mock-offline-fg", "compute_backend": "cpu-simd", "kv_precision": "gsq_q4_0", "kv_seq_len": 32768, "model_sha256": GGUF_SHA}})
                else:
                    self._send(404, {{"error": "not_found"}})

            def do_POST(self) -> None:
                length = int(self.headers.get("Content-Length", "0"))
                raw_req = self.rfile.read(length)
                if FORWARD_URL:
                    time.sleep(0.03)
                    req = urllib_request.Request(
                        f"{{FORWARD_URL}}{{self.path}}",
                        data=raw_req,
                        headers={{"Content-Type": "application/json", "Accept": "application/json"}},
                        method="POST",
                    )
                    with opener.open(req, timeout=15.0) as r:
                        doc = json.loads(r.read().decode("utf-8"))
                        self._send(int(getattr(r, "status", 200)), doc)
                    return
                body = json.loads(raw_req.decode("utf-8"))
                prompt = body["messages"][1]["content"]
                self._send(
                    200,
                    {{
                        "id": "chatcmpl-local",
                        "choices": [{{"index": 0, "message": {{"role": "assistant", "content": _local_reply(prompt)}}, "finish_reason": "stop"}}],
                        "usage": {{"prompt_tokens": 28, "completion_tokens": 9}},
                    }},
                )

        srv = ThreadingHTTPServer(("127.0.0.1", port), _ServeHandler)
        srv.serve_forever()
        """
    )
    script_path.write_text(code, encoding="utf-8")
    script_path.chmod(script_path.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)


class TestVerifyOfflineFallbackZeroEgress(unittest.TestCase):
    def test_01_caller_provided_loopback_endpoint_is_unverified_and_fails_gate(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            gguf = root / "cached.gguf"
            gguf_bytes = b"GGUF_ZERO_EGRESS_CALLER_ENDPOINT_TEST"
            gguf.write_bytes(gguf_bytes)
            gguf_sha = hashlib.sha256(gguf_bytes).hexdigest()

            upstream_srv, upstream_port, _hits = _start_mock_upstream_server(gguf_sha)
            try:
                rcpt = ze.verify_cached_offline_fallback_zero_egress(
                    model_id="mock-offline-fg",
                    gguf_path=gguf,
                    endpoint_base_url=f"http://127.0.0.1:{upstream_port}",
                    device="cpu",
                    repo_root=REPO_ROOT,
                )
            finally:
                upstream_srv.shutdown()
                upstream_srv.server_close()

            audit = rcpt["zero_egress_audit"]
            self.assertEqual(rcpt["passed_count"], 3)
            self.assertEqual(rcpt["total_count"], 3)
            self.assertIs(audit["caller_provided_endpoint"], True)
            self.assertIs(audit["endpoint_is_loopback"], True)
            self.assertIs(audit["proxy_env_stripped"], False)
            self.assertIs(audit["loopback_transport_verified"], False)
            self.assertIs(audit["process_tree_sockets_inspected"], False)
            self.assertIs(audit["os_socket_counter_verified"], False)
            self.assertIs(audit["zero_egress_verified"], False)
            self.assertIs(rcpt["offline_fallback_gate_passed"], False)
            self.assertIn("caller_provided_endpoint_egress_unverified", rcpt["gate_blocking_reasons"])
            self.assertIn("loopback_transport_not_verified", rcpt["gate_blocking_reasons"])
            self.assertIn("os_socket_counter_unverified", rcpt["gate_blocking_reasons"])

    def test_02_loopback_forwarding_reverse_proxy_canary_fails_gate_both_caller_and_spawned(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            gguf = root / "canary.gguf"
            gguf_bytes = b"GGUF_REVERSE_PROXY_CANARY_BYTES"
            gguf.write_bytes(gguf_bytes)
            gguf_sha = hashlib.sha256(gguf_bytes).hexdigest()

            upstream_srv, upstream_port, upstream_hits = _start_mock_upstream_server(gguf_sha)
            upstream_url = f"http://127.0.0.1:{upstream_port}"
            proxy_srv, proxy_port = _start_loopback_reverse_proxy(upstream_url)
            try:
                # Case A: Caller supplies loopback reverse proxy `--endpoint-url` that forwards upstream
                rcpt_caller_proxy = ze.verify_cached_offline_fallback_zero_egress(
                    model_id="mock-offline-fg",
                    gguf_path=gguf,
                    endpoint_base_url=f"http://127.0.0.1:{proxy_port}",
                    device="cpu",
                    repo_root=REPO_ROOT,
                )
                self.assertGreaterEqual(len(upstream_hits), 5)
                self.assertEqual(rcpt_caller_proxy["passed_count"], 3)
                audit_a = rcpt_caller_proxy["zero_egress_audit"]
                self.assertIs(audit_a["caller_provided_endpoint"], True)
                self.assertIs(audit_a["proxy_env_stripped"], False)
                self.assertIs(audit_a["loopback_transport_verified"], False)
                self.assertIs(audit_a["os_socket_counter_verified"], False)
                self.assertIs(audit_a["zero_egress_verified"], False)
                self.assertIs(rcpt_caller_proxy["offline_fallback_gate_passed"], False)

                # Case B: Spawned `selfware_bin` forwards via proxy AND its descendant child opens a non-loopback socket
                upstream_hits.clear()
                fake_proc_b = root / "proc_canary_child"
                mock_bin_b = root / "mock_selfware_proxy_canary.py"
                _write_mock_selfware_bin(
                    mock_bin_b,
                    gguf_sha256=gguf_sha,
                    forward_upstream_url=upstream_url,
                    spawn_wildcard_child=True,
                    fake_proc_root=fake_proc_b,
                    netns_isolated=True,
                    non_lo_tx_bytes=0,
                    non_lo_tx_packets=0,
                )
                rcpt_spawned_canary = ze.verify_cached_offline_fallback_zero_egress(
                    model_id="mock-offline-fg",
                    gguf_path=gguf,
                    selfware_bin=mock_bin_b,
                    device="cpu",
                    repo_root=REPO_ROOT,
                    _proc_root=fake_proc_b,
                )
                self.assertGreaterEqual(len(upstream_hits), 5)
                audit_b = rcpt_spawned_canary["zero_egress_audit"]
                self.assertIs(audit_b["caller_provided_endpoint"], False)
                self.assertIs(audit_b["proxy_env_stripped"], True)
                self.assertIs(audit_b["loopback_transport_verified"], True)
                self.assertIs(audit_b["process_tree_sockets_inspected"], True)
                # Recursive process-tree inspection catches descendant child's wildcard 0.0.0.0 (`*:port`) socket!
                self.assertGreater(audit_b["non_loopback_sockets_observed"], 0)
                self.assertIs(audit_b["zero_egress_verified"], False)
                self.assertIs(rcpt_spawned_canary["offline_fallback_gate_passed"], False)
                self.assertTrue(
                    any(r.startswith("non_loopback_os_sockets_observed:") for r in rcpt_spawned_canary["gate_blocking_reasons"])
                )

                # Case C: Spawned `selfware_bin` with zero non-loopback sockets at sample points,
                #         but WITHOUT verified cumulative isolated Linux netns counters -> MUST still fail gate!
                mock_bin_c = root / "mock_selfware_no_netns.py"
                _write_mock_selfware_bin(
                    mock_bin_c,
                    gguf_sha256=gguf_sha,
                    forward_upstream_url=upstream_url,
                    spawn_wildcard_child=False,
                    fake_proc_root=None,
                )
                rcpt_unmeasured_netns = ze.verify_cached_offline_fallback_zero_egress(
                    model_id="mock-offline-fg",
                    gguf_path=gguf,
                    selfware_bin=mock_bin_c,
                    device="cpu",
                    repo_root=REPO_ROOT,
                    _proc_root=root / "nonexistent_proc",
                )
                audit_c = rcpt_unmeasured_netns["zero_egress_audit"]
                self.assertIs(audit_c["loopback_transport_verified"], True)
                self.assertIs(audit_c["process_tree_sockets_inspected"], True)
                self.assertEqual(audit_c["non_loopback_sockets_observed"], 0)
                self.assertIs(audit_c["os_socket_counter_verified"], False)
                self.assertIs(audit_c["zero_egress_verified"], False)
                self.assertIs(rcpt_unmeasured_netns["offline_fallback_gate_passed"], False)
                self.assertIn("os_socket_counter_unverified", rcpt_unmeasured_netns["gate_blocking_reasons"])
            finally:
                proxy_srv.shutdown()
                proxy_srv.server_close()
                upstream_srv.shutdown()
                upstream_srv.server_close()

    def test_03_hermetic_linux_netns_proc_net_dev_counter_positive_and_nonzero_tx_negative(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            gguf = root / "netns.gguf"
            gguf_bytes = b"GGUF_HERMETIC_LINUX_NETNS_COUNTER_BYTES"
            gguf.write_bytes(gguf_bytes)
            gguf_sha = hashlib.sha256(gguf_bytes).hexdigest()

            old_http_proxy = os.environ.get("HTTP_PROXY")
            os.environ["HTTP_PROXY"] = "http://198.51.100.99:8080"
            try:
                # 1. Positive case: verifier-spawned child + stripped proxy env + recursive socket inspection
                #    (0 non-loopback sockets across preflight, mid-request, post-eval) + isolated Linux netns
                #    with cumulative non-`lo` `tx_bytes == 0` and `tx_packets == 0` -> PASSES!
                proc_ok = root / "proc_isolated_zero_tx"
                bin_ok = root / "mock_selfware_isolated_ok.py"
                _write_mock_selfware_bin(
                    bin_ok,
                    gguf_sha256=gguf_sha,
                    fake_proc_root=proc_ok,
                    netns_isolated=True,
                    non_lo_tx_bytes=0,
                    non_lo_tx_packets=0,
                )
                rcpt_ok = ze.verify_cached_offline_fallback_zero_egress(
                    model_id="mock-offline-fg",
                    gguf_path=gguf,
                    selfware_bin=bin_ok,
                    device="cpu",
                    repo_root=REPO_ROOT,
                    _proc_root=proc_ok,
                )
                audit_ok = rcpt_ok["zero_egress_audit"]
                self.assertIs(audit_ok["caller_provided_endpoint"], False)
                self.assertIs(audit_ok["proxy_env_stripped"], True)
                self.assertIs(audit_ok["loopback_transport_verified"], True)
                self.assertIs(audit_ok["process_tree_sockets_inspected"], True)
                self.assertEqual(audit_ok["non_loopback_sockets_observed"], 0)
                self.assertIs(audit_ok["os_socket_counter_verified"], True)
                self.assertEqual(audit_ok["os_egress_bytes_measured"], 0)
                self.assertEqual(audit_ok["os_egress_packets_measured"], 0)
                self.assertIs(audit_ok["zero_egress_verified"], True)
                self.assertEqual(rcpt_ok["gate_blocking_reasons"], [])
                self.assertIs(rcpt_ok["offline_fallback_gate_passed"], True)

                phases = [s["phase"] for s in audit_ok["os_socket_snapshot_samples"]]
                self.assertIn("preflight", phases)
                self.assertIn("post_eval", phases)
                self.assertTrue(any(p.startswith("mid_request:") for p in phases))

                # 2. Negative sibling A: isolated netns where `eth0` transmitted 1 packet (64 bytes) -> FAILS!
                proc_tx = root / "proc_isolated_nonzero_tx"
                bin_tx = root / "mock_selfware_nonzero_tx.py"
                _write_mock_selfware_bin(
                    bin_tx,
                    gguf_sha256=gguf_sha,
                    fake_proc_root=proc_tx,
                    netns_isolated=True,
                    non_lo_tx_bytes=64,
                    non_lo_tx_packets=1,
                )
                rcpt_tx = ze.verify_cached_offline_fallback_zero_egress(
                    model_id="mock-offline-fg",
                    gguf_path=gguf,
                    selfware_bin=bin_tx,
                    device="cpu",
                    repo_root=REPO_ROOT,
                    _proc_root=proc_tx,
                )
                audit_tx = rcpt_tx["zero_egress_audit"]
                self.assertIs(audit_tx["os_socket_counter_verified"], False)
                self.assertEqual(audit_tx["os_egress_bytes_measured"], 64)
                self.assertEqual(audit_tx["os_egress_packets_measured"], 1)
                self.assertIs(audit_tx["zero_egress_verified"], False)
                self.assertIs(rcpt_tx["offline_fallback_gate_passed"], False)
                self.assertTrue(
                    any(r.startswith("os_netns_non_zero_egress_detected:") for r in rcpt_tx["gate_blocking_reasons"])
                )

                # 3. Negative sibling B: shared non-isolated host netns (matches /proc/1/ns/net + active eth0 route) -> FAILS!
                proc_shared = root / "proc_shared_host_ns"
                bin_shared = root / "mock_selfware_shared_ns.py"
                _write_mock_selfware_bin(
                    bin_shared,
                    gguf_sha256=gguf_sha,
                    fake_proc_root=proc_shared,
                    netns_isolated=False,
                    non_lo_tx_bytes=0,
                    non_lo_tx_packets=0,
                )
                rcpt_shared = ze.verify_cached_offline_fallback_zero_egress(
                    model_id="mock-offline-fg",
                    gguf_path=gguf,
                    selfware_bin=bin_shared,
                    device="cpu",
                    repo_root=REPO_ROOT,
                    _proc_root=proc_shared,
                )
                audit_shared = rcpt_shared["zero_egress_audit"]
                self.assertIs(audit_shared["os_socket_counter_verified"], False)
                self.assertIs(audit_shared["zero_egress_verified"], False)
                self.assertIs(rcpt_shared["offline_fallback_gate_passed"], False)
            finally:
                if old_http_proxy is None:
                    os.environ.pop("HTTP_PROXY", None)
                else:
                    os.environ["HTTP_PROXY"] = old_http_proxy

    def test_04_non_loopback_url_rejection_proc_net_tcp_decoder_and_cli_append_only(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            gguf = root / "cli.gguf"
            gguf_bytes = b"GGUF_CLI_AND_PROC_NET_TCP_BYTES"
            gguf.write_bytes(gguf_bytes)
            gguf_sha = hashlib.sha256(gguf_bytes).hexdigest()

            with self.assertRaises(ValueError):
                ze.verify_cached_offline_fallback_zero_egress(
                    model_id="bad-remote",
                    gguf_path=gguf,
                    endpoint_base_url="http://198.51.100.42:8787",
                    repo_root=REPO_ROOT,
                )

            # Verify /proc/<pid>/fd + /proc/<pid>/net/tcp inode matching detects non-loopback sockets
            proc_sim = root / "proc_tcp_inode"
            fd_dir = proc_sim / "4242" / "fd"
            net_dir = proc_sim / "4242" / "net"
            fd_dir.mkdir(parents=True)
            net_dir.mkdir(parents=True)
            os.symlink("socket:[77701]", fd_dir / "3")
            os.symlink("socket:[77702]", fd_dir / "4")
            loop_hex = int.from_bytes(bytes([127, 0, 0, 1]), sys.byteorder)
            ext_hex = int.from_bytes(bytes([198, 51, 100, 10]), sys.byteorder)
            tcp_table = (
                "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n"
                f"   0: {loop_hex:08X}:230E 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 77701 1 0\n"
                f"   1: {loop_hex:08X}:D123 {ext_hex:08X}:01BB 01 00000000:00000000 00:00000000 00000000  1000        0 77702 1 0\n"
            )
            (net_dir / "tcp").write_text(tcp_table, encoding="utf-8")
            captured, obs, non_loop = ze._inspect_proc_net_sockets_for_tree([4242], proc_root=proc_sim)
            self.assertTrue(captured)
            self.assertEqual(len(obs), 2)
            self.assertEqual(len(non_loop), 1)
            self.assertIn("198.51.100.10:443", non_loop[0])

            # Verify CLI main() exit code 1 on caller-provided endpoint and append-only O_EXCL protection
            upstream_srv, upstream_port, _hits = _start_mock_upstream_server(gguf_sha)
            out_json = root / "rcpt.json"
            out_md = root / "rcpt.md"
            try:
                rc = ze.main(
                    [
                        "--gguf",
                        str(gguf),
                        "--model-id",
                        "mock-offline-fg",
                        "--endpoint-url",
                        f"http://127.0.0.1:{upstream_port}",
                        "--json-out",
                        str(out_json),
                        "--md-out",
                        str(out_md),
                    ]
                )
                self.assertEqual(rc, 1)
                self.assertTrue(out_json.is_file())
                self.assertTrue(out_md.is_file())
                with self.assertRaises(FileExistsError):
                    ze.main(
                        [
                            "--gguf",
                            str(gguf),
                            "--model-id",
                            "mock-offline-fg",
                            "--endpoint-url",
                            f"http://127.0.0.1:{upstream_port}",
                            "--json-out",
                            str(out_json),
                        ]
                    )
            finally:
                upstream_srv.shutdown()
                upstream_srv.server_close()


if __name__ == "__main__":
    unittest.main()
