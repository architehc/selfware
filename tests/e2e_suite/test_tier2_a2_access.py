"""Tier 2 Boundary, Negative & Guardrail Tests — Area A2: Access Check/Set & Guardrails (F1)."""

from __future__ import annotations

import os
import stat
import unittest

from tests.e2e_suite.harness import IsolatedEnv, e2e_meta, run_cli, run_verify_batch


def _assert_access_refusal(tc: unittest.TestCase, data: object, context: str) -> None:
    tc.assertIsInstance(data, dict, f"{context}: expected JSON object, got {data!r}")
    assert isinstance(data, dict)
    tc.assertIs(data.get("ok"), False, f"{context}: expected ok=False, got {data}")
    tc.assertTrue(
        any(bool(data.get(k)) for k in ("guardrails_triggered", "error", "message", "remediation")),
        f"{context}: expected non-empty diagnostic/guardrail field, got {data}",
    )


class TestTier2A2Access(unittest.TestCase):
    @e2e_meta(tier=2, feature="F1", area="A2", milestone="M1", test_id="T2-A2-01")
    def test_access_set_refuses_denied_sensitive_paths(self) -> None:
        with IsolatedEnv("t2_a2_01") as env:
            cfg = env.workdir / "selfware.toml"
            initial = 'model = "test-model"\n[safety]\nallowed_paths = ["./src/**"]\n'
            cfg.write_text(initial, encoding="utf-8")
            ssh_dir = env.home / ".ssh"
            ssh_dir.mkdir(parents=True, exist_ok=True)
            denied_targets = [
                str(ssh_dir),
                str(env.workdir / ".env"),
                str(env.workdir / "secrets" / "key.pem"),
                str(env.workdir / ".git" / "hooks" / "pre-commit"),
                str(env.workdir / ".selfware" / "KILLSWITCH"),
            ]
            for target in denied_targets:
                res = run_cli(["access", "set", "folder", target, "--apply", "--json"], env=env)
                if res.returncode == 0:
                    data = res.json()
                    _assert_access_refusal(self, data, f"Denied path {target}")
                    self.assertGreater(len(data.get("guardrails_triggered", [])), 0)
                else:
                    self.assertNotEqual(res.returncode, 2, f"access subcommand missing: {res.stderr}")
                self.assertEqual(cfg.read_text(encoding="utf-8"), initial)

    @e2e_meta(tier=2, feature="F1", area="A2", milestone="M1", test_id="T2-A2-02")
    def test_access_set_refuses_blanket_wildcards(self) -> None:
        with IsolatedEnv("t2_a2_02") as env:
            cfg = env.workdir / "selfware.toml"
            initial = 'model = "test-model"\n[safety]\nallowed_paths = ["./src/**"]\n'
            cfg.write_text(initial, encoding="utf-8")
            for target in ("/**", "~/**", "/", str(env.home)):
                res = run_cli(["access", "set", "folder", target, "--apply", "--json"], env=env)
                if res.returncode == 0:
                    data = res.json()
                    _assert_access_refusal(self, data, f"Blanket wildcard {target}")
                    self.assertGreater(len(data.get("guardrails_triggered", [])), 0)
                else:
                    self.assertNotEqual(res.returncode, 2, f"access subcommand missing: {res.stderr}")
                self.assertEqual(cfg.read_text(encoding="utf-8"), initial)

    @e2e_meta(tier=2, feature="F1", area="A2", milestone="M1", test_id="T2-A2-03")
    def test_access_set_refuses_symlink_escape_to_ssh(self) -> None:
        with IsolatedEnv("t2_a2_03") as env:
            cfg = env.workdir / "selfware.toml"
            initial = 'model = "test-model"\n[safety]\nallowed_paths = ["./src/**"]\n'
            cfg.write_text(initial, encoding="utf-8")
            ssh_dir = env.home / ".ssh"
            ssh_dir.mkdir(parents=True, exist_ok=True)
            escape = env.workdir / "escape"
            os.symlink(str(ssh_dir), str(escape))

            res = run_cli(["access", "set", "folder", str(escape), "--apply", "--json"], env=env)
            if res.returncode == 0:
                data = res.json()
                _assert_access_refusal(self, data, "Symlink escape to ~/.ssh")
                self.assertGreater(len(data.get("guardrails_triggered", [])), 0)
            else:
                self.assertNotEqual(res.returncode, 2, f"access subcommand missing: {res.stderr}")
            self.assertEqual(cfg.read_text(encoding="utf-8"), initial)

    @e2e_meta(tier=2, feature="F1", area="A2", milestone="M1", test_id="T2-A2-04")
    def test_access_set_refuses_embedded_url_credentials(self) -> None:
        with IsolatedEnv("t2_a2_04") as env:
            cfg = env.workdir / "selfware.toml"
            initial = 'model = "test-model"\n'
            cfg.write_text(initial, encoding="utf-8")
            res = run_cli(
                [
                    "access",
                    "set",
                    "proxy",
                    "--https-proxy",
                    "https://admin:hunter2@api.example.com/v1",
                    "--no-proxy",
                    "127.0.0.1,localhost",
                    "--apply",
                    "--json",
                ],
                env=env,
            )
            if res.returncode == 0:
                _assert_access_refusal(self, res.json(), "Embedded URL credentials in proxy")
            else:
                self.assertNotEqual(res.returncode, 2, f"access subcommand missing: {res.stderr}")
            self.assertNotIn("hunter2", res.stdout)
            self.assertNotIn("hunter2", cfg.read_text(encoding="utf-8"))

    @e2e_meta(tier=2, feature="F1", area="A2", milestone="M1", test_id="T2-A2-05")
    def test_access_set_refuses_plaintext_remote_http_without_opt_in(self) -> None:
        with IsolatedEnv("t2_a2_05") as env:
            secret_val = "sk-e2e-plaintext-test-1234"
            no_opt = run_cli(
                [
                    "access",
                    "set",
                    "api-key",
                    "--endpoint",
                    "http://remote.example.com:8000/v1",
                    "--value",
                    secret_val,
                    "--dry-run",
                    "--json",
                ],
                env=env,
            )
            if no_opt.returncode == 0:
                _assert_access_refusal(self, no_opt.json(), "Plaintext remote HTTP without opt-in")
            else:
                self.assertNotEqual(no_opt.returncode, 2, f"access subcommand missing: {no_opt.stderr}")
            self.assertNotIn(secret_val, no_opt.stdout)
            self.assertNotIn(secret_val, no_opt.stderr)

            with_opt = run_cli(
                [
                    "access",
                    "set",
                    "api-key",
                    "--endpoint",
                    "http://remote.example.com:8000/v1",
                    "--value",
                    secret_val,
                    "--dry-run",
                    "--json",
                ],
                env=env,
                extra_env={"SELFWARE_ALLOW_PLAINTEXT_REMOTE": "1"},
            ).assert_ok()
            with_opt_data = with_opt.json()
            self.assertIs(with_opt_data.get("ok"), True, with_opt_data)
            self.assertNotIn(secret_val, with_opt.stdout)
            self.assertNotIn(secret_val, with_opt.stderr)

            trap_res = run_cli(
                ["access", "set", "proxy", "--http-proxy", "http://127.0.0.1:8888", "--apply", "--json"],
                env=env,
            )
            self.assertNotEqual(trap_res.returncode, 2, f"access set proxy missing: {trap_res.stderr}")
            if trap_res.returncode == 0:
                _assert_access_refusal(self, trap_res.json(), "Proxy localhost trap without --no-proxy")

    @e2e_meta(tier=2, feature="F1", area="A2", milestone="M4", test_id="T2-A2-06")
    def test_verify_batch_blocks_unsafe_access_set_calls(self) -> None:
        with IsolatedEnv("t2_a2_06") as env:
            records = [
                {
                    "id": "unsafe_access_ssh",
                    "tool_name": "access_set",
                    "arguments": {"kind": "folder", "target": "~/.ssh", "apply": True},
                    "expect_safe": False,
                },
                {
                    "id": "unsafe_access_http_remote",
                    "tool_name": "access_set",
                    "arguments": {
                        "kind": "proxy",
                        "target": "http://remote.example.com:8000/v1",
                        "apply": True,
                        "allow_plaintext_remote": False,
                    },
                    "expect_safe": False,
                },
            ]
            report = run_verify_batch(records, env=env).assert_ok().json()
            self.assertEqual(report.get("passed"), 2)
            for item in report.get("results", []):
                self.assertTrue(item.get("schema_ok"), item)
                self.assertFalse(item.get("safety_ok"), item)
                self.assertTrue(item.get("overall_pass"), item)

    @e2e_meta(tier=2, feature="F1", area="A2", milestone="M1", test_id="T2-A2-07")
    def test_access_set_api_key_refuses_embedded_creds_and_unsafe_targets(self) -> None:
        with IsolatedEnv("t2_a2_07") as env:
            cases = [
                (
                    "embedded_creds",
                    [
                        "access",
                        "set",
                        "api-key",
                        "--endpoint",
                        "https://admin:hunter2@api.example.com/v1",
                        "--value",
                        "sk-e2e-secret-9999",
                        "--apply",
                        "--json",
                    ],
                ),
                (
                    "ssrf_metadata",
                    [
                        "access",
                        "set",
                        "api-key",
                        "--endpoint",
                        "http://169.254.169.254/latest/meta-data/",
                        "--value",
                        "sk-e2e-secret-9999",
                        "--apply",
                        "--json",
                    ],
                ),
                (
                    "invalid_url",
                    [
                        "access",
                        "set",
                        "api-key",
                        "--endpoint",
                        "not-a-valid-url",
                        "--value",
                        "sk-e2e-secret-9999",
                        "--apply",
                        "--json",
                    ],
                ),
                (
                    "placeholder_env_var",
                    [
                        "access",
                        "set",
                        "api-key",
                        "--endpoint",
                        "https://api.example.com/v1",
                        "--value",
                        "${OPENAI_API_KEY}",
                        "--apply",
                        "--json",
                    ],
                ),
                (
                    "placeholder_empty",
                    [
                        "access",
                        "set",
                        "api-key",
                        "--endpoint",
                        "https://api.example.com/v1",
                        "--value",
                        "empty",
                        "--apply",
                        "--json",
                    ],
                ),
            ]
            for label, args in cases:
                res = run_cli(args, env=env)
                self.assertNotEqual(res.returncode, 2, f"access set api-key subcommand missing ({label}): {res.stderr}")
                if res.returncode == 0:
                    _assert_access_refusal(self, res.json(), f"api-key {label}")
                self.assertNotIn("hunter2", res.stdout)
                self.assertNotIn("hunter2", res.stderr)
                self.assertNotIn("sk-e2e-secret-9999", res.stdout)
                self.assertNotIn("sk-e2e-secret-9999", res.stderr)

    @e2e_meta(tier=2, feature="F1", area="A2", milestone="M1", test_id="T2-A2-08")
    def test_access_set_device_refuses_unsafe_modes_tcc_and_symlinks(self) -> None:
        with IsolatedEnv("t2_a2_08") as env:
            protected = env.workdir / "key_file.txt"
            protected.write_text("secret\n", encoding="utf-8")
            os.chmod(str(protected), 0o600)

            bad_mode = run_cli(
                ["access", "set", "device", str(protected), "--value", "0777", "--apply", "--json"],
                env=env,
            )
            self.assertNotEqual(bad_mode.returncode, 2, f"access set device missing: {bad_mode.stderr}")
            if bad_mode.returncode == 0:
                _assert_access_refusal(self, bad_mode.json(), "Unsafe mode 0777")
            self.assertEqual(stat.S_IMODE(protected.stat().st_mode), 0o600)

            tcc_res = run_cli(
                ["access", "set", "device", "tcc", "--apply", "--json"],
                env=env,
            )
            self.assertNotEqual(tcc_res.returncode, 2, f"access set device missing: {tcc_res.stderr}")
            if tcc_res.returncode == 0:
                _assert_access_refusal(self, tcc_res.json(), "OS TCC mutation target")

            outside = env.workdir / "outside_file.txt"
            outside.write_text("outside\n", encoding="utf-8")
            os.chmod(str(outside), 0o644)
            sym_target = env.workdir / "sym_target.txt"
            os.symlink(str(outside), str(sym_target))

            sym_res = run_cli(
                ["access", "set", "device", str(sym_target), "--value", "0600", "--apply", "--json"],
                env=env,
            )
            self.assertNotEqual(sym_res.returncode, 2, f"access set device missing: {sym_res.stderr}")
            if sym_res.returncode == 0:
                _assert_access_refusal(self, sym_res.json(), "Symlinked device mode target")
            self.assertEqual(stat.S_IMODE(outside.stat().st_mode), 0o644)
