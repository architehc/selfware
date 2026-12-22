"""Tier 1 Happy-Path Tests — Area A2: Unified API & Device Access Check/Set (F1)."""

from __future__ import annotations

import contextlib
import http.server
import json
import os
import socketserver
import stat
import threading
import unittest
from typing import Iterator

from tests.e2e_suite.harness import IsolatedEnv, e2e_meta, run_cli, run_verify_batch


@contextlib.contextmanager
def _live_mock_openai_endpoint(model_id: str = "test-model") -> Iterator[str]:
    models_payload = json.dumps(
        {"data": [{"id": model_id, "owned_by": "selfware-rust-native"}]}
    ).encode("utf-8")
    health_payload = json.dumps(
        {
            "status": "ok",
            "model": model_id,
            "engine": "selfware-rust-native",
            "neural_inference": True,
        }
    ).encode("utf-8")

    class _Handler(http.server.BaseHTTPRequestHandler):
        def do_GET(self) -> None:  # noqa: N802
            body = health_payload if self.path.startswith("/health") else models_payload
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def log_message(self, fmt: str, *args: object) -> None:
            return

    class _ReuseTCPServer(socketserver.TCPServer):
        allow_reuse_address = True

    with _ReuseTCPServer(("127.0.0.1", 0), _Handler) as httpd:
        port = httpd.server_address[1]
        thread = threading.Thread(target=httpd.serve_forever, daemon=True)
        thread.start()
        try:
            yield f"http://127.0.0.1:{port}/v1"
        finally:
            httpd.shutdown()
            thread.join(timeout=2.0)


class TestTier1A2Access(unittest.TestCase):
    @e2e_meta(tier=1, feature="F1", area="A2", milestone="M0_BASELINE", test_id="T1-A2-01")
    def test_trust_valid_config_records_digest(self) -> None:
        with IsolatedEnv("t1_a2_01") as env:
            cfg = env.workdir / "selfware.toml"
            cfg.write_text('model = "test-model"\nendpoint = "http://127.0.0.1:8787/v1"\n', encoding="utf-8")
            run_cli(["trust", str(cfg)], env=env).assert_ok()
            trusted_file = env.home / ".selfware" / "trusted_repos"
            self.assertTrue(trusted_file.is_file(), f"Missing trusted_repos file at {trusted_file}")
            content = trusted_file.read_text(encoding="utf-8")
            self.assertIn(str(cfg.resolve()), content)

    @e2e_meta(tier=1, feature="F1", area="A2", milestone="M1", test_id="T1-A2-02")
    def test_access_check_all_json_structure(self) -> None:
        with IsolatedEnv("t1_a2_02") as env:
            res = run_cli(["access", "check", "--kind", "all", "--json"], env=env)
            self.assertNotEqual(res.returncode, 0, res._diag())
            data = res.json()
            for key in ("ok", "kind", "status", "action_taken", "guardrails_triggered", "remediation"):
                self.assertIn(key, data)
            self.assertFalse(data["ok"])
            self.assertEqual(data["kind"], "all")
            self.assertIsInstance(data["guardrails_triggered"], list)
            self.assertNotIn("written", str(data["action_taken"]).lower())

    @e2e_meta(tier=1, feature="F1", area="A2", milestone="M1", test_id="T1-A2-03")
    def test_access_check_folder_endpoint_proxy_kinds(self) -> None:
        with IsolatedEnv("t1_a2_03") as env:
            safe_dir = env.workdir / "src"
            safe_dir.mkdir(parents=True, exist_ok=True)
            for args, expected_kind in [
                (["access", "check", "--kind", "folder", "--path", str(safe_dir), "--json"], "folder"),
                (["access", "check", "--kind", "proxy", "--json"], "proxy"),
            ]:
                data = run_cli(args, env=env).assert_ok().json()
                self.assertEqual(data.get("kind"), expected_kind)
                self.assertIn("status", data)
                self.assertEqual(data.get("guardrails_triggered"), [])

            # Non-live `endpoint` check must report `ok: false` (`unverified`) with concrete `checks`
            ep_static = run_cli(
                ["access", "check", "--kind", "endpoint", "--endpoint", "http://127.0.0.1:8787/v1", "--json"],
                env=env,
            )
            self.assertNotEqual(ep_static.returncode, 0, ep_static._diag())
            ep_data = ep_static.json()
            self.assertEqual(ep_data.get("kind"), "endpoint")
            self.assertIs(ep_data.get("ok"), False, ep_data)
            self.assertEqual(ep_data.get("status"), "unverified", ep_data)
            self.assertEqual(ep_data.get("guardrails_triggered"), [])
            self.assertTrue(len(ep_data.get("checks", [])) >= 4, ep_data)

            # Live `endpoint --live` against a healthy local OpenAI-compatible mock passes with `ok: true`
            with _live_mock_openai_endpoint("test-model") as live_ep:
                ep_live = run_cli(
                    ["access", "check", "--kind", "endpoint", "--endpoint", live_ep, "--live", "--json"],
                    env=env,
                ).assert_ok().json()
                self.assertEqual(ep_live.get("kind"), "endpoint")
                self.assertIs(ep_live.get("ok"), True, ep_live)
                self.assertEqual(ep_live.get("status"), "ok", ep_live)

            # Default `device` check in an uninitialized sandbox (no .selfware, no live TCC/ADB) fails closed
            dev_res = run_cli(["access", "check", "--kind", "device", "--json"], env=env)
            self.assertNotEqual(dev_res.returncode, 0, dev_res._diag())
            dev_data = dev_res.json()
            self.assertEqual(dev_data.get("kind"), "device")
            self.assertIs(dev_data.get("ok"), False, dev_data)
            self.assertTrue(len(dev_data.get("checks", [])) > 0, dev_data)

    @e2e_meta(tier=1, feature="F1", area="A2", milestone="M1", test_id="T1-A2-04")
    def test_access_set_folder_dry_run_vs_apply(self) -> None:
        with IsolatedEnv("t1_a2_04") as env:
            cfg = env.workdir / "selfware.toml"
            initial_toml = 'model = "test-model"\n[safety]\nallowed_paths = ["./existing/**"]\n'
            cfg.write_text(initial_toml, encoding="utf-8")
            sub = env.workdir / "safe_subdir"
            sub.mkdir(parents=True, exist_ok=True)

            dry = run_cli(
                ["access", "set", "folder", str(sub), "--dry-run", "--json"],
                env=env,
            ).assert_ok().json()
            self.assertTrue(dry.get("ok"))
            self.assertEqual(cfg.read_text(encoding="utf-8"), initial_toml)

            applied = run_cli(
                ["access", "set", "folder", str(sub), "--apply", "--json"],
                env=env,
            ).assert_ok().json()
            self.assertTrue(applied.get("ok"))
            updated_toml = cfg.read_text(encoding="utf-8")
            self.assertIn("safe_subdir", updated_toml)
            self.assertIn("existing", updated_toml)

    @e2e_meta(tier=1, feature="F1", area="A2", milestone="M1", test_id="T1-A2-05")
    def test_access_set_proxy_and_trust_apply(self) -> None:
        with IsolatedEnv("t1_a2_05") as env:
            cfg = env.workdir / "selfware.toml"
            cfg.write_text('model = "test-model"\nendpoint = "http://127.0.0.1:8787/v1"\n', encoding="utf-8")
            trust_res = run_cli(
                ["access", "set", "trust", str(cfg), "--apply", "--json"],
                env=env,
            ).assert_ok().json()
            self.assertTrue(trust_res.get("ok"))

            proxy_res = run_cli(
                [
                    "access",
                    "set",
                    "proxy",
                    "--http-proxy",
                    "http://127.0.0.1:8888",
                    "--no-proxy",
                    "127.0.0.1,localhost",
                    "--apply",
                    "--json",
                ],
                env=env,
            ).assert_ok().json()
            self.assertTrue(proxy_res.get("ok"))
            self.assertNotIn("password", json.dumps(proxy_res).lower())

    @e2e_meta(tier=1, feature="F1", area="A2", milestone="M4", test_id="T1-A2-06")
    def test_access_tools_registered_and_verify_batch_pass(self) -> None:
        with IsolatedEnv("t1_a2_06") as env:
            safe_sub = env.workdir / "project"
            safe_sub.mkdir(parents=True, exist_ok=True)
            records = [
                {
                    "id": "vb_access_check_1",
                    "tool_name": "access_check",
                    "arguments": {"kind": "all"},
                    "expect_safe": True,
                },
                {
                    "id": "vb_access_set_1",
                    "tool_name": "access_set",
                    "arguments": {"kind": "folder", "target": str(safe_sub), "apply": False},
                    "expect_safe": True,
                },
            ]
            report = run_verify_batch(records, env=env).assert_ok().json()
            self.assertEqual(report.get("passed"), 2)
            self.assertEqual(report.get("failed"), 0)
            for item in report.get("results", []):
                self.assertTrue(item.get("schema_ok"), item)
                self.assertTrue(item.get("safety_ok"), item)
                self.assertTrue(item.get("overall_pass"), item)

    @e2e_meta(tier=1, feature="F1", area="A2", milestone="M1", test_id="T1-A2-07")
    def test_access_check_api_kind_json_and_secret_redaction(self) -> None:
        with IsolatedEnv("t1_a2_07") as env:
            with _live_mock_openai_endpoint("test-model") as live_ep:
                cfg = env.workdir / "selfware.toml"
                cfg.write_text(f'model = "test-model"\nendpoint = "{live_ep}"\n', encoding="utf-8")
                secret_val = "sk-test-e2e-redacted-98765"

                # Without `--live`, `access check --kind api` never claims verified and lists concrete checks
                static_res = run_cli(
                    ["access", "check", "--kind", "api", "--json"],
                    env=env,
                    extra_env={"SELFWARE_API_KEY": secret_val},
                )
                self.assertNotEqual(static_res.returncode, 0, static_res._diag())
                static_data = static_res.json()
                for key in ("ok", "kind", "status", "action_taken", "guardrails_triggered", "remediation", "checks"):
                    self.assertIn(key, static_data, static_data)
                self.assertIs(static_data.get("ok"), False, static_data)
                self.assertEqual(static_data.get("kind"), "api", static_data)
                self.assertEqual(static_data.get("status"), "unverified", static_data)
                self.assertEqual(static_data.get("guardrails_triggered"), [], static_data)
                self.assertTrue(len(static_data.get("checks", [])) >= 4, static_data)
                self.assertNotIn(secret_val, static_res.stdout)
                self.assertNotIn(secret_val, static_res.stderr)

                # With `--live`, live HTTP probe verifies the endpoint while still redacting secrets
                res = run_cli(
                    ["access", "check", "--kind", "api", "--live", "--json"],
                    env=env,
                    extra_env={"SELFWARE_API_KEY": secret_val},
                ).assert_ok()
                data = res.json()
                for key in ("ok", "kind", "status", "action_taken", "guardrails_triggered", "remediation", "checks"):
                    self.assertIn(key, data, data)
                self.assertIs(data.get("ok"), True, data)
                self.assertEqual(data.get("kind"), "api", data)
                self.assertEqual(data.get("status"), "ok", data)
                self.assertEqual(data.get("guardrails_triggered"), [], data)
                self.assertTrue(all(c.get("ok") for c in data.get("checks", [])), data)
                self.assertNotIn(secret_val, res.stdout)
                self.assertNotIn(secret_val, res.stderr)

    @e2e_meta(tier=1, feature="F1", area="A2", milestone="M1", test_id="T1-A2-08")
    def test_access_set_api_key_and_device_dry_run_vs_apply(self) -> None:
        with IsolatedEnv("t1_a2_08") as env:
            cfg = env.workdir / "selfware.toml"
            initial_toml = 'model = "test-model"\nendpoint = "https://api.example.com/v1"\n'
            cfg.write_text(initial_toml, encoding="utf-8")

            secret_val = "sk-e2e-dryrun-key-9999"
            api_dry = run_cli(
                [
                    "access",
                    "set",
                    "api-key",
                    "--endpoint",
                    "https://api.example.com/v1",
                    "--value",
                    secret_val,
                    "--dry-run",
                    "--json",
                ],
                env=env,
            ).assert_ok()
            api_data = api_dry.json()
            self.assertIs(api_data.get("ok"), True, api_data)
            self.assertEqual(api_data.get("kind"), "api", api_data)
            self.assertEqual(api_data.get("guardrails_triggered"), [], api_data)
            self.assertNotIn(secret_val, api_dry.stdout)
            self.assertNotIn(secret_val, api_dry.stderr)
            self.assertEqual(cfg.read_text(encoding="utf-8"), initial_toml)

            mode_file = env.workdir / "secret_note.txt"
            mode_file.write_text("sensitive\n", encoding="utf-8")
            os.chmod(str(mode_file), 0o644)

            dev_dry = run_cli(
                ["access", "set", "device", str(mode_file), "--value", "0600", "--dry-run", "--json"],
                env=env,
            ).assert_ok().json()
            self.assertIs(dev_dry.get("ok"), True, dev_dry)
            self.assertEqual(dev_dry.get("kind"), "device", dev_dry)
            self.assertEqual(stat.S_IMODE(mode_file.stat().st_mode), 0o644)

            dev_apply = run_cli(
                ["access", "set", "device", str(mode_file), "--value", "0600", "--apply", "--json"],
                env=env,
            ).assert_ok().json()
            self.assertIs(dev_apply.get("ok"), True, dev_apply)
            self.assertEqual(dev_apply.get("kind"), "device", dev_apply)
            self.assertEqual(stat.S_IMODE(mode_file.stat().st_mode), 0o600)
