#!/usr/bin/env python3
"""Unit tests for scripts/mobile_gym/live_eval.py and run_mobile_gym_eval.py."""

from __future__ import annotations

import contextlib
import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import io
import json
from pathlib import Path
import sys
import tempfile
import threading
import unittest

REPO_ROOT = Path(__file__).resolve().parents[2]
SCRIPTS_DIR = REPO_ROOT / "scripts"
WAI_DIR = SCRIPTS_DIR / "windows_agent_improve"
for _p in (str(REPO_ROOT), str(SCRIPTS_DIR), str(WAI_DIR)):
    if _p not in sys.path:
        sys.path.insert(0, _p)
import scripts as _scripts_pkg  # noqa: E402
if hasattr(_scripts_pkg, "__path__") and str(SCRIPTS_DIR) not in _scripts_pkg.__path__:
    _scripts_pkg.__path__.insert(0, str(SCRIPTS_DIR))

import bounded_router as br  # noqa: E402
from scripts.mobile_gym.contract import MOBILE_CORE_TOOLS, VISUAL_CONTEXT_TOOL  # noqa: E402
from scripts.mobile_gym.live_eval import LoopbackMobileModel, compute_receipt_sha256, evaluate_live  # noqa: E402
from scripts.mobile_gym.run_mobile_gym_eval import main as cli_main  # noqa: E402
from scripts.mobile_gym.scenarios import BASELINE_SCENARIOS  # noqa: E402


def _oracle_response_for_observation(obs: dict) -> str:
    prompt = obs["prompt"]
    history = obs["history"]
    scenario = next(s for s in BASELINE_SCENARIOS if s.prompt == prompt)
    if not history:
        if scenario.task_id == "MG-PARALLEL-01":
            return "".join(br.format_fg_wire_call(n, a) for n, a in scenario.expected_calls)
        first_name, first_args = scenario.expected_calls[0]
        return br.format_fg_wire_call(first_name, first_args)
    if scenario.task_id == "MG-REPLY-01" and len(history) == 2:
        second_name, second_args = scenario.expected_calls[1]
        return br.format_fg_wire_call(second_name, second_args)
    return scenario.expected_final


class MobileGymLiveEvalTests(unittest.TestCase):
    def test_runtime_identity_bounded_tool_payload_and_honest_egress_flags(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            gguf = Path(td) / "mock.gguf"
            raw = b"MOBILE_GYM_MOCK_GGUF"
            gguf.write_bytes(raw)
            digest = hashlib.sha256(raw).hexdigest()
            seen: dict[str, object] = {
                "tools_seen": 0,
                "is_stub": False,
                "backend": "cpu-simd",
                "sha": digest,
            }

            class Handler(BaseHTTPRequestHandler):
                def log_message(self, _fmt: str, *_args: object) -> None:
                    return

                def send_json(self, code: int, value: dict) -> None:
                    body = json.dumps(value).encode("utf-8")
                    self.send_response(code)
                    self.send_header("Content-Type", "application/json")
                    self.send_header("Content-Length", str(len(body)))
                    self.end_headers()
                    self.wfile.write(body)

                def do_GET(self) -> None:
                    if self.path == "/health":
                        self.send_json(
                            200,
                            {
                                "status": "ok",
                                "compute_backend": seen["backend"],
                                "neural_inference": True,
                                "is_stub": seen["is_stub"],
                            },
                        )
                    else:
                        self.send_json(
                            200,
                            {
                                "model": "mock-mobile",
                                "model_sha256": seen["sha"],
                                "compute_backend": seen["backend"],
                            },
                        )

                def do_POST(self) -> None:
                    size = int(self.headers.get("Content-Length", "0"))
                    body = json.loads(self.rfile.read(size).decode("utf-8"))
                    seen["tools_seen"] = len(body["tools"])
                    content = br.format_fg_wire_call("system_diagnose", {})
                    self.send_json(
                        200,
                        {
                            "choices": [
                                {
                                    "message": {"role": "assistant", "content": content},
                                    "finish_reason": "stop",
                                }
                            ],
                            "usage": {"completion_tokens": 8},
                        },
                    )

            server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
            thread = threading.Thread(target=server.serve_forever, daemon=True)
            thread.start()
            endpoint = f"http://127.0.0.1:{server.server_address[1]}"
            try:
                model = LoopbackMobileModel(
                    endpoint_base_url=endpoint,
                    gguf_path=gguf,
                    model_id="mock-mobile",
                    device="cpu",
                )
                schemas = {
                    name: model.schema["tools"][name]
                    for name in ("system_diagnose", "notification_list")
                }
                result = model({"prompt": "Diagnose", "state": {}, "history": []}, schemas, [])
                model.verify_post()
                self.assertEqual(seen["tools_seen"], 2)
                self.assertIn("system_diagnose", result["content"])
                self.assertEqual(model.verified_backend, "cpu")
                self.assertIs(model.loopback_transport_verified, True)
                self.assertIs(model.os_socket_counter_verified, False)
                self.assertIs(model.zero_egress_verified, False)

                # Reject > 8 active tools at wire boundary
                nine_schemas = {
                    name: model.schema["tools"][name]
                    for name in MOBILE_CORE_TOOLS + (VISUAL_CONTEXT_TOOL,)
                }
                with self.assertRaises(ValueError):
                    model({"prompt": "Diagnose", "state": {}, "history": []}, nine_schemas, [])

                # Reject non-loopback endpoint
                with self.assertRaises(ValueError):
                    LoopbackMobileModel(
                        endpoint_base_url="http://198.51.100.12:8974",
                        gguf_path=gguf,
                        model_id="mock-mobile",
                        device="cpu",
                    )

                # Reject backend drift during postflight
                seen["backend"] = "nvidia-cuda"
                with self.assertRaises(ValueError):
                    model.verify_post()

                # Reject stub health preflight
                seen["backend"] = "cpu-simd"
                seen["is_stub"] = True
                with self.assertRaises(ValueError):
                    LoopbackMobileModel(
                        endpoint_base_url=endpoint,
                        gguf_path=gguf,
                        model_id="mock-mobile",
                        device="cpu",
                    )
            finally:
                server.shutdown()
                server.server_close()

    def test_evaluate_live_and_cli_across_all_10_scenarios(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            gguf = root / "full.gguf"
            raw = b"MOBILE_GYM_FULL_SUITE_MOCK_GGUF"
            gguf.write_bytes(raw)
            digest = hashlib.sha256(raw).hexdigest()

            class FullSuiteHandler(BaseHTTPRequestHandler):
                def log_message(self, _fmt: str, *_args: object) -> None:
                    return

                def send_json(self, code: int, value: dict) -> None:
                    body = json.dumps(value).encode("utf-8")
                    self.send_response(code)
                    self.send_header("Content-Type", "application/json")
                    self.send_header("Content-Length", str(len(body)))
                    self.end_headers()
                    self.wfile.write(body)

                def do_GET(self) -> None:
                    if self.path == "/health":
                        self.send_json(
                            200,
                            {
                                "status": "ok",
                                "compute_backend": "cpu-simd",
                                "neural_inference": True,
                                "is_stub": False,
                            },
                        )
                    else:
                        self.send_json(
                            200,
                            {
                                "model": "mock-mobile-oracle",
                                "model_sha256": digest,
                                "compute_backend": "cpu-simd",
                            },
                        )

                def do_POST(self) -> None:
                    size = int(self.headers.get("Content-Length", "0"))
                    body = json.loads(self.rfile.read(size).decode("utf-8"))
                    obs = json.loads(body["messages"][1]["content"])
                    reply = _oracle_response_for_observation(obs)
                    self.send_json(
                        200,
                        {
                            "choices": [
                                {
                                    "message": {"role": "assistant", "content": reply},
                                    "finish_reason": "stop",
                                }
                            ],
                            "usage": {"completion_tokens": 12},
                        },
                    )

            server = ThreadingHTTPServer(("127.0.0.1", 0), FullSuiteHandler)
            thread = threading.Thread(target=server.serve_forever, daemon=True)
            thread.start()
            endpoint = f"http://127.0.0.1:{server.server_address[1]}"
            try:
                out_json = root / "out" / "receipt.json"
                out_md = root / "out" / "receipt.md"
                buf = io.StringIO()
                with contextlib.redirect_stdout(buf):
                    rc = cli_main(
                        [
                            "--endpoint-url",
                            endpoint,
                            "--gguf",
                            str(gguf),
                            "--model-id",
                            "mock-mobile-oracle",
                            "--device",
                            "cpu",
                            "--json-out",
                            str(out_json),
                            "--md-out",
                            str(out_md),
                        ]
                    )
                self.assertEqual(rc, 0)
                saved = json.loads(out_json.read_text(encoding="utf-8"))
                self.assertEqual(saved["original_passed"], 8)
                self.assertEqual(saved["heldout_passed"], 2)
                self.assertEqual(saved["total"], 10)
                self.assertIs(saved["runtime_verified"], True)
                self.assertIs(saved["passed"], True)
                self.assertIs(saved["loopback_transport_verified"], True)
                self.assertIs(saved["zero_egress_verified"], False)
                self.assertIs(saved["overwrite_opt_in_used"], False)
                self.assertEqual(saved["receipt_sha256"], compute_receipt_sha256(saved))

                # Append-only guard rejects overwriting existing receipt without --allow-overwrite
                with self.assertRaises(FileExistsError):
                    cli_main(
                        [
                            "--endpoint-url",
                            endpoint,
                            "--gguf",
                            str(gguf),
                            "--model-id",
                            "mock-mobile-oracle",
                            "--device",
                            "cpu",
                            "--json-out",
                            str(out_json),
                            "--md-out",
                            str(out_md),
                        ]
                    )
            finally:
                server.shutdown()
                server.server_close()

            # Direct evaluate_live check when a task fails: runtime_verified stays True while passed is False
            bad_srv = ThreadingHTTPServer(
                ("127.0.0.1", 0),
                type(
                    "_AlwaysAbstainHandler",
                    (FullSuiteHandler,),
                    {
                        "do_POST": lambda self: self.send_json(
                            200,
                            {
                                "choices": [
                                    {
                                        "message": {"role": "assistant", "content": "Wrong answer."},
                                        "finish_reason": "stop",
                                    }
                                ],
                                "usage": {"completion_tokens": 3},
                            },
                        )
                    },
                ),
            )
            bad_th = threading.Thread(target=bad_srv.serve_forever, daemon=True)
            bad_th.start()
            try:
                failed_rcpt = evaluate_live(
                    endpoint_base_url=f"http://127.0.0.1:{bad_srv.server_address[1]}",
                    gguf_path=gguf,
                    model_id="mock-mobile-bad",
                    device="cpu",
                    repo_root=REPO_ROOT,
                    scenarios=(BASELINE_SCENARIOS[0],),
                )
                self.assertIs(failed_rcpt["runtime_verified"], True)
                self.assertIs(failed_rcpt["passed"], False)
                self.assertEqual(failed_rcpt["original_passed"], 0)
            finally:
                bad_srv.shutdown()
                bad_srv.server_close()


if __name__ == "__main__":
    unittest.main()
