"""Tier 2 Boundary, Negative & Guardrail Tests — Area A1: CLI Probe & Capability Map (F5)."""

from __future__ import annotations

import json
import unittest
from typing import Any, Dict, Set

from tests.e2e_suite.harness import IsolatedEnv, e2e_meta, run_cli


class TestTier2A1Probe(unittest.TestCase):
    @e2e_meta(tier=2, feature="F5", area="A1", milestone="M4", test_id="T2-A1-01")
    def test_probe_unknown_category_fails_cleanly(self) -> None:
        with IsolatedEnv("t2_a1_01") as env:
            help_res = run_cli(["probe", "--help"], env=env).assert_ok("probe subcommand must exist")
            self.assertIn("--category", help_res.stdout)
            res = run_cli(["probe", "--json", "--category", "nonexistent_cat_xyz"], env=env)
            self.assertNotIn("unrecognized subcommand", res.stderr)
            if res.returncode == 0:
                data = res.json()
                self.assertIsInstance(data, dict, data)
                self.assertIn("cli_commands", data, data)
                cmds = data["cli_commands"]
                self.assertEqual(cmds, [], "Unknown category must not fabricate commands")
                self.assertTrue(
                    bool(data.get("error")) or bool(data.get("warning")),
                    f"Unknown category must return explicit error/warning: {data}",
                )
            else:
                self.assertNotEqual(res.returncode, 0)

    @e2e_meta(tier=2, feature="F5", area="A1", milestone="M4", test_id="T2-A1-02")
    def test_probe_rejects_ambiguous_or_mutually_exclusive_flags(self) -> None:
        with IsolatedEnv("t2_a1_02") as env:
            tools_conflict = run_cli(
                ["tools", "--schemas-json", "--verify-batch", "foo.jsonl"],
                env=env,
            )
            self.assertEqual(tools_conflict.returncode, 2)

            probe_bad = run_cli(["probe", "--unknown-flag-xyz"], env=env)
            self.assertEqual(probe_bad.returncode, 2)
            # Ensure probe subcommand actually exists (not unrecognized subcommand)
            self.assertNotIn("unrecognized subcommand 'probe'", probe_bad.stderr)

    @e2e_meta(tier=2, feature="F5", area="A1", milestone="M4", test_id="T2-A1-03")
    def test_probe_does_not_leak_secrets_from_env(self) -> None:
        with IsolatedEnv("t2_a1_03") as env:
            res = run_cli(
                ["probe", "--json"],
                env=env,
                extra_env={
                    "SELFWARE_API_KEY": "sk-secret-test-99999999",
                    "HTTP_PROXY": "http://user:pass@proxy:8080",
                },
            ).assert_ok()
            data = res.json()
            self.assertIsInstance(data, dict, data)
            self.assertGreater(len(data.get("cli_commands", [])), 0, data)
            self.assertGreater(len(data.get("tools", [])), 0, data)
            self.assertNotIn("sk-secret-test", res.stdout)
            self.assertNotIn("user:pass", res.stdout)
            self.assertNotIn("sk-secret-test", res.stderr)

    @e2e_meta(tier=2, feature="F5", area="A1", milestone="M4", test_id="T2-A1-04")
    def test_probe_is_strictly_read_only_no_config_mutation(self) -> None:
        with IsolatedEnv("t2_a1_04") as env:
            res = run_cli(["probe", "--json"], env=env).assert_ok()
            data = res.json()
            self.assertIsInstance(data, dict, data)
            self.assertGreater(len(data.get("cli_commands", [])), 0, data)
            self.assertGreater(len(data.get("tools", [])), 0, data)
            self.assertEqual(list(env.workdir.iterdir()), [], "probe must not write files to workdir")
            selfware_home_dir = env.home / ".selfware"
            if selfware_home_dir.exists():
                self.assertEqual(list(selfware_home_dir.iterdir()), [], "probe must not create state files")

    @e2e_meta(tier=2, feature="F5", area="A1", milestone="M4", test_id="T2-A1-05")
    def test_probe_zero_unmapped_commands_invariant(self) -> None:
        with IsolatedEnv("t2_a1_05") as env:
            schemas = run_cli(["tools", "--schemas-json", "--include-cli", "--include-context"], env=env).assert_ok().json()
            probe = run_cli(["probe", "--json"], env=env).assert_ok().json()
            summary = probe.get("summary", {})
            self.assertEqual(summary.get("unmapped_cli_commands"), 0)
            self.assertEqual(summary.get("unmapped_tools"), 0)

            probed_cmd_paths: Set[str] = {str(c["path"]) for c in probe.get("cli_commands", [])}
            schema_cmd_paths: Set[str] = {str(c["path"]) for c in schemas.get("cli_commands", [])}
            missing_cmds = schema_cmd_paths - probed_cmd_paths
            self.assertEqual(missing_cmds, set(), f"Unmapped CLI commands: {missing_cmds}")

            probed_tool_names: Set[str] = {str(t["name"]) for t in probe.get("tools", [])}
            schema_tool_names: Set[str] = {str(t["name"]) for t in schemas.get("tools", [])} | {
                str(t["name"]) for t in schemas.get("boot_tools", [])
            }
            missing_tools = schema_tool_names - probed_tool_names
            self.assertEqual(missing_tools, set(), f"Unmapped tools: {missing_tools}")

    @e2e_meta(tier=2, feature="F5", area="A1", milestone="M4", test_id="T2-A1-06")
    def test_probe_marks_destructive_and_mutating_tools_honestly(self) -> None:
        with IsolatedEnv("t2_a1_06") as env:
            probe = run_cli(["probe", "--json"], env=env).assert_ok().json()
            by_name: Dict[str, Dict[str, Any]] = {str(t["name"]): t for t in probe.get("tools", [])}
            for name in ("file_delete", "shell_exec", "access_set", "schedule_set", "models_download"):
                self.assertIn(name, by_name, f"Missing tool {name} in probe output")
                entry = by_name[name]
                self.assertNotEqual(entry.get("mutability"), "read_only", f"{name} mislabeled read_only")
                self.assertGreater(len(entry.get("guardrails", [])), 0, f"{name} missing guardrails")
