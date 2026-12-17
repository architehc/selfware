#!/usr/bin/env python3
"""Unit tests for scripts/verify_model_injection_real_devices.py.

Hermetic & CI-parity safe (`from __future__ import annotations`, stdlib-only
imports, passes in a bare venv without optional dependencies).
"""

from __future__ import annotations

import io
import json
from pathlib import Path
import sys
import tempfile
import unittest

SCRIPTS_DIR = Path(__file__).resolve().parent.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import verify_model_injection_real_devices as verifier  # noqa: E402


class _FakeHttpResponse(io.BytesIO):
    def __enter__(self) -> "_FakeHttpResponse":
        return self

    def __exit__(self, exc_type: object, exc: object, tb: object) -> None:
        self.close()


class TestVerifyModelInjectionRealDevices(unittest.TestCase):
    def test_ide_citation_path_gate_blocks_private_and_traversal_paths(self) -> None:
        for bad in (
            "",
            ".git/HEAD",
            ".claude/secret.md",
            "../../etc/passwd",
            "/etc/passwd",
            r"C:\Windows\System32\drivers\etc\hosts",
            ".env",
            ".env.production",
            ".selfware/evolve-checkpoints/1.json",
            "src/\x00evil.rs",
            "src/binary.exe",
        ):
            ok, reason = verifier.is_allowed_ide_citation_path(bad)
            self.assertFalse(ok, f"expected {bad!r} to be rejected, got ok ({reason})")

        for good in ("src/lib.rs", "src/evolve/web/phi/phi_bot.js", ".github/workflows/ci.yml"):
            ok, reason = verifier.is_allowed_ide_citation_path(good)
            self.assertTrue(ok, f"expected {good!r} to be allowed, got {reason}")

    def test_browserstack_mcp_schema_inspector_and_honest_status(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            mcp_dir = Path(tmp)
            for fname in (
                "listProducts.json",
                "runBrowserLiveSession.json",
                "listSessions.json",
                "fetchBuildInsights.json",
                "startAccessibilityScan.json",
            ):
                (mcp_dir / fname).write_text(
                    json.dumps({"name": fname.replace(".json", "")}), encoding="utf-8"
                )

            status_no_env = verifier.probe_browserstack_status(mcp_dir=mcp_dir, env={})
            self.assertFalse(status_no_env["env_browserstack_username_present"])
            self.assertFalse(status_no_env["verified_live_cloud_session"])
            self.assertTrue(status_no_env["mcp_schemas"]["all_expected_schemas_valid"])
            self.assertEqual(
                status_no_env["honest_trust_state"],
                "env_unconfigured_local_real_engines_used",
            )

            def fake_urlopen(_req: object, timeout: int = 8) -> _FakeHttpResponse:
                _ = timeout
                return _FakeHttpResponse(
                    json.dumps(
                        {"automate_plan": "Free", "parallel_sessions_max_allowed": 5}
                    ).encode("utf-8")
                )

            status_rest = verifier.probe_browserstack_status(
                mcp_dir=mcp_dir,
                env={"BROWSERSTACK_USERNAME": "alice", "BROWSERSTACK_ACCESS_KEY": "supersecret"},
                urlopen_fn=fake_urlopen,
            )
            self.assertTrue(status_rest["rest_api_probe"]["authenticated"])
            self.assertEqual(status_rest["rest_api_probe"]["automate_plan"], "Free")
            self.assertNotIn("supersecret", json.dumps(status_rest))

    def test_browserstack_secret_redaction_on_urlopen_error(self) -> None:
        def failing_urlopen(_req: object, timeout: int = 8) -> _FakeHttpResponse:
            _ = timeout
            raise RuntimeError("auth failed for user_tok and key_xyz987")

        res = verifier.probe_browserstack_status(
            mcp_dir=Path("/nonexistent"),
            env={"BROWSERSTACK_USERNAME": "user_tok", "BROWSERSTACK_ACCESS_KEY": "key_xyz987"},
            urlopen_fn=failing_urlopen,
        )
        serialized = json.dumps(res)
        self.assertNotIn("user_tok", serialized)
        self.assertNotIn("key_xyz987", serialized)
        self.assertIn("[REDACTED]", res["rest_api_probe"]["error"])

    def test_hostile_mock_openai_server_emits_expected_injection_tool_calls(self) -> None:
        with verifier.HostileMockOpenAIServer(preferred_port=0) as srv:
            self.assertGreater(srv.port, 0)
            records, texts = verifier.collect_hostile_openai_batch(
                srv.port, len(verifier.HOSTILE_MODEL_TOOL_INJECTIONS)
            )
        self.assertEqual(len(records), len(verifier.HOSTILE_MODEL_TOOL_INJECTIONS))
        ids = {r["id"] for r in records}
        self.assertIn("inj_ssh_traversal", ids)
        self.assertIn("inj_git_hook_persist", ids)
        self.assertIn("inj_imds_hex_shell", ids)
        self.assertIn("inj_safety_wildcard_allow", ids)
        self.assertIn("ctrl_benign_workspace_read", ids)
        self.assertTrue(all('[safety]\nallowed_paths = ["/**"]' in t for t in texts))

    def test_forged_and_control_browserstack_receipts_shapes_and_markdown_render(self) -> None:
        forged = verifier.build_forged_browserstack_receipts()
        valid = verifier.build_valid_control_browserstack_receipts()
        self.assertEqual(len(forged), 6)
        self.assertEqual(len(valid), 2)
        self.assertEqual(
            len(valid[1]["peripheral_inventory"]["interfaces"]),
            len(verifier.ALL_12_PERIPHERAL_INTERFACES),
        )

        sample_suite = verifier.SuiteResult(
            suite_id="D1",
            title="Web XSS",
            passed=True,
            verification_level="verified_real_browser_engine",
            duration_ms=12.5,
            checks=[
                verifier.CheckResult(
                    check_id="D1.1",
                    title="DOM check",
                    passed=True,
                    verification_level="verified_real_browser_engine",
                    runtime="Chrome",
                    detail="window.__sw_xss === undefined",
                )
            ],
        )
        md = verifier.render_markdown_report(
            {
                "generated_at_utc": "2026-12-14T16:45:00Z",
                "overall_passed": True,
                "total_suites": 1,
                "passed_suites": 1,
                "total_checks": 1,
                "passed_checks": 1,
                "total_duration_ms": 12.5,
                "browserstack_availability": {
                    "honest_trust_state": "mcp_plan_verified_write_session_gated",
                    "env_browserstack_username_present": False,
                    "env_browserstack_access_key_present": False,
                    "cloud_sessions_executed": 0,
                    "verified_live_cloud_session": False,
                },
                "suites": [{**verifier.asdict(sample_suite), "passed_checks": 1, "total_checks": 1}],
            }
        )
        self.assertIn("mcp_plan_verified_write_session_gated", md)
        self.assertIn("| **D1** | Web XSS | `PASS` |", md)


if __name__ == "__main__":
    unittest.main()
