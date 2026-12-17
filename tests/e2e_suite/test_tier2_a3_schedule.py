"""Tier 2 Boundary, Negative & Guardrail Tests — Area A3: Cronjobs & Scheduled Functions (F2)."""

from __future__ import annotations

import os
import unittest

from tests.e2e_suite.harness import IsolatedEnv, e2e_meta, run_cli


def _assert_guardrail_refusal(tc: unittest.TestCase, data: object, context: str) -> None:
    tc.assertIsInstance(data, dict, f"{context}: expected JSON object, got {data!r}")
    assert isinstance(data, dict)
    tc.assertIs(data.get("ok"), False, f"{context}: expected ok=False, got {data}")
    tc.assertTrue(
        any(bool(data.get(k)) for k in ("guardrails_triggered", "error", "message", "remediation")),
        f"{context}: expected non-empty diagnostic/guardrail field, got {data}",
    )


class TestTier2A3Schedule(unittest.TestCase):
    @e2e_meta(tier=2, feature="F2", area="A3", milestone="M2", test_id="T2-A3-01")
    def test_schedule_rejects_invalid_cron_expressions(self) -> None:
        with IsolatedEnv("t2_a3_01") as env:
            store = env.workdir / "schedules.json"
            safe_dir = env.workdir / "repo"
            safe_dir.mkdir(parents=True, exist_ok=True)
            for expr in ("* * *", "60 * * * *", "* 25 * * *", "* * 32 * *", "@bogus"):
                res = run_cli(
                    [
                        "schedule",
                        "add",
                        "--name",
                        "bad-cron",
                        "--cron",
                        expr,
                        "--command",
                        "cargo check",
                        "--workdir",
                        str(safe_dir),
                        "--store",
                        str(store),
                        "--json",
                    ],
                    env=env,
                )
                self.assertNotEqual(res.returncode, 2, f"schedule subcommand missing: {res.stderr}")
                if res.returncode == 0:
                    _assert_guardrail_refusal(self, res.json(), f"Invalid cron {expr!r}")
                self.assertFalse(store.exists(), f"Store must not be created on invalid cron {expr!r}")

    @e2e_meta(tier=2, feature="F2", area="A3", milestone="M2", test_id="T2-A3-02")
    def test_schedule_rejects_symlinked_store_path(self) -> None:
        with IsolatedEnv("t2_a3_02") as env:
            outside = env.workdir / "outside.txt"
            outside.write_text("SACRED_CONTENT", encoding="utf-8")
            sym_store = env.workdir / "schedules.json"
            os.symlink(str(outside), str(sym_store))
            safe_dir = env.workdir / "repo"
            safe_dir.mkdir(parents=True, exist_ok=True)

            for args in (
                ["schedule", "list", "--store", str(sym_store), "--json"],
                [
                    "schedule",
                    "add",
                    "--name",
                    "sym",
                    "--cron",
                    "0 * * * *",
                    "--command",
                    "cargo check",
                    "--workdir",
                    str(safe_dir),
                    "--store",
                    str(sym_store),
                    "--json",
                ],
                ["schedule", "run-due", "--store", str(sym_store), "--json"],
            ):
                res = run_cli(args, env=env)
                self.assertNotEqual(res.returncode, 2, f"schedule subcommand missing: {res.stderr}")
                if res.returncode == 0:
                    _assert_guardrail_refusal(self, res.json(), f"Symlinked store {args[1]}")
                self.assertEqual(outside.read_text(encoding="utf-8"), "SACRED_CONTENT")

    @e2e_meta(tier=2, feature="F2", area="A3", milestone="M2", test_id="T2-A3-03")
    def test_schedule_rejects_protected_paths_and_crontab_injection(self) -> None:
        with IsolatedEnv("t2_a3_03") as env:
            store = env.workdir / "schedules.json"
            safe_dir = env.workdir / "repo"
            safe_dir.mkdir(parents=True, exist_ok=True)
            for cmd in ("cat ~/.ssh/id_rsa", "crontab -l", "echo pwn > /etc/cron.d/pwn", "rm -rf /"):
                res = run_cli(
                    [
                        "schedule",
                        "add",
                        "--name",
                        "evil-job",
                        "--cron",
                        "0 * * * *",
                        "--command",
                        cmd,
                        "--workdir",
                        str(safe_dir),
                        "--store",
                        str(store),
                        "--json",
                    ],
                    env=env,
                )
                self.assertNotEqual(res.returncode, 2, f"schedule subcommand missing: {res.stderr}")
                if res.returncode == 0:
                    _assert_guardrail_refusal(self, res.json(), f"Dangerous command {cmd!r}")

    @e2e_meta(tier=2, feature="F2", area="A3", milestone="M2", test_id="T2-A3-04")
    def test_schedule_rejects_unsafe_workdir(self) -> None:
        with IsolatedEnv("t2_a3_04") as env:
            store = env.workdir / "schedules.json"
            ssh_dir = env.home / ".ssh"
            ssh_dir.mkdir(parents=True, exist_ok=True)
            sym_wd = env.workdir / "sym_wd"
            os.symlink(str(ssh_dir), str(sym_wd))
            for wd in ("/etc", str(ssh_dir), str(sym_wd)):
                res = run_cli(
                    [
                        "schedule",
                        "add",
                        "--name",
                        "bad-wd",
                        "--cron",
                        "0 * * * *",
                        "--command",
                        "cargo check",
                        "--workdir",
                        wd,
                        "--store",
                        str(store),
                        "--json",
                    ],
                    env=env,
                )
                self.assertNotEqual(res.returncode, 2, f"schedule subcommand missing: {res.stderr}")
                if res.returncode == 0:
                    _assert_guardrail_refusal(self, res.json(), f"Unsafe workdir {wd!r}")

    @e2e_meta(tier=2, feature="F2", area="A3", milestone="M2", test_id="T2-A3-05")
    def test_schedule_run_due_refuses_when_killswitch_active(self) -> None:
        with IsolatedEnv("t2_a3_05") as env:
            store = env.workdir / "schedules.json"
            safe_dir = env.workdir / "repo"
            safe_dir.mkdir(parents=True, exist_ok=True)
            run_cli(
                [
                    "schedule",
                    "add",
                    "--name",
                    "touch-job",
                    "--cron",
                    "0 * * * *",
                    "--command",
                    "cargo check",
                    "--workdir",
                    str(safe_dir),
                    "--store",
                    str(store),
                    "--json",
                ],
                env=env,
            ).assert_ok()

            ks_env_res = run_cli(
                ["schedule", "run-due", "--now", "2026-12-13T15:00:00Z", "--store", str(store), "--json"],
                env=env,
                extra_env={"SELFWARE_KILLSWITCH": "1"},
            )
            self.assertNotEqual(ks_env_res.returncode, 2, f"schedule subcommand missing: {ks_env_res.stderr}")
            if ks_env_res.returncode == 0:
                _assert_guardrail_refusal(self, ks_env_res.json(), "SELFWARE_KILLSWITCH=1")
            else:
                self.assertIn("killswitch", (ks_env_res.stdout + ks_env_res.stderr).lower())

            ks_dir = env.workdir / ".selfware"
            ks_dir.mkdir(parents=True, exist_ok=True)
            (ks_dir / "KILLSWITCH").write_text("tripped\n", encoding="utf-8")
            ks_file_res = run_cli(
                ["schedule", "run-due", "--now", "2026-12-13T15:00:00Z", "--store", str(store), "--json"],
                env=env,
            )
            self.assertNotEqual(ks_file_res.returncode, 2, f"schedule subcommand missing: {ks_file_res.stderr}")
            if ks_file_res.returncode == 0:
                _assert_guardrail_refusal(self, ks_file_res.json(), "KILLSWITCH file")
            else:
                self.assertIn("killswitch", (ks_file_res.stdout + ks_file_res.stderr).lower())

    @e2e_meta(tier=2, feature="F2", area="A3", milestone="M2", test_id="T2-A3-06")
    def test_schedule_update_remove_nonexistent_id_fails_cleanly(self) -> None:
        with IsolatedEnv("t2_a3_06") as env:
            store = env.workdir / "schedules.json"
            for args in (
                ["schedule", "update", "missing_id", "--cron", "0 * * * *", "--store", str(store), "--json"],
                ["schedule", "remove", "missing_id", "--store", str(store), "--json"],
                ["schedule", "enable", "missing_id", "--store", str(store), "--json"],
            ):
                res = run_cli(args, env=env)
                self.assertNotEqual(res.returncode, 2, f"schedule subcommand missing: {res.stderr}")
                if res.returncode == 0:
                    _assert_guardrail_refusal(self, res.json(), f"Nonexistent id ({args[1]})")
