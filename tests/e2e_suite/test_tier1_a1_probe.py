"""Tier 1 Happy-Path Tests — Area A1: CLI Probe & Capability Map (F5)."""

from __future__ import annotations

import unittest
from typing import Any, Dict, List, Set

from tests.e2e_suite.harness import IsolatedEnv, e2e_meta, run_cli


class TestTier1A1Probe(unittest.TestCase):
    @e2e_meta(tier=1, feature="F5", area="A1", milestone="M0_BASELINE", test_id="T1-A1-01")
    def test_tools_schemas_json_baseline_export(self) -> None:
        with IsolatedEnv("t1_a1_01") as env:
            res = run_cli(["tools", "--schemas-json"], env=env).assert_ok()
            data = res.json()
            self.assertEqual(data.get("version"), "1.0")
            tools = data.get("tools", [])
            boot_tools = data.get("boot_tools", [])
            cli_commands = data.get("cli_commands", [])
            self.assertIsInstance(tools, list)
            self.assertGreaterEqual(len(tools), 107)
            self.assertGreaterEqual(len(boot_tools), 26)
            self.assertEqual(data.get("boot_schema_count"), len(boot_tools))
            self.assertGreaterEqual(len(cli_commands), 98)
            for t in tools:
                self.assertIn("name", t)
                self.assertIn("parameters", t)
                self.assertIn("source", t)

    @e2e_meta(tier=1, feature="F5", area="A1", milestone="M4", test_id="T1-A1-02")
    def test_probe_json_full_capability_map_schema(self) -> None:
        with IsolatedEnv("t1_a1_02") as env:
            res = run_cli(["probe", "--json"], env=env).assert_ok()
            data = res.json()
            self.assertEqual(data.get("version"), "1.0")
            self.assertIsInstance(data.get("cli_commands"), list)
            self.assertGreater(len(data["cli_commands"]), 0)
            self.assertIsInstance(data.get("tools"), list)
            self.assertGreater(len(data["tools"]), 0)
            summary = data.get("summary", {})
            self.assertIsInstance(summary, dict)
            self.assertGreater(summary.get("cli_command_count", 0), 0)
            self.assertGreater(summary.get("tool_count", 0), 0)
            self.assertGreaterEqual(summary.get("boot_tool_count", 0), 26)
            self.assertEqual(summary.get("unmapped_cli_commands"), 0)
            self.assertEqual(summary.get("unmapped_tools"), 0)

    @e2e_meta(tier=1, feature="F5", area="A1", milestone="M4", test_id="T1-A1-03")
    def test_probe_json_command_metadata_fields(self) -> None:
        required_keys = {
            "path",
            "aliases",
            "about",
            "hidden",
            "category",
            "mutability",
            "access_requirements",
            "guardrails",
            "supports_json",
            "interactive",
            "mapped_tools",
            "args",
        }
        with IsolatedEnv("t1_a1_03") as env:
            data = run_cli(["probe", "--json"], env=env).assert_ok().json()
            cmds: List[Dict[str, Any]] = data.get("cli_commands", [])
            self.assertGreater(len(cmds), 0)
            for cmd in cmds:
                missing = required_keys - set(cmd.keys())
                self.assertEqual(missing, set(), f"Missing keys on command {cmd.get('path')}: {missing}")
                self.assertIn(cmd["mutability"], {"read_only", "mutating", "destructive"})
                self.assertIsInstance(cmd["aliases"], list)
                self.assertIsInstance(cmd["access_requirements"], list)
                self.assertIsInstance(cmd["guardrails"], list)
                self.assertIsInstance(cmd["mapped_tools"], list)
                self.assertIsInstance(cmd["args"], list)

    @e2e_meta(tier=1, feature="F5", area="A1", milestone="M4", test_id="T1-A1-04")
    def test_probe_json_covers_all_four_tool_sources(self) -> None:
        with IsolatedEnv("t1_a1_04") as env:
            data = run_cli(["probe", "--json"], env=env).assert_ok().json()
            tools: List[Dict[str, Any]] = data.get("tools", [])
            sources: Set[str] = {str(t.get("source")) for t in tools}
            self.assertEqual(sources, {"registry", "fim", "context", "boot"})
            names: Set[str] = {str(t.get("name")) for t in tools}
            self.assertIn("file_fim_edit", names)
            ctx_tools = [n for n in names if n.startswith("context_")]
            self.assertGreaterEqual(len(ctx_tools), 7)
            for expected in (
                "access_check",
                "access_set",
                "schedule_list",
                "schedule_set",
                "models_search",
                "models_select",
                "models_download",
            ):
                self.assertIn(expected, names)

    @e2e_meta(tier=1, feature="F5", area="A1", milestone="M4", test_id="T1-A1-05")
    def test_probe_category_and_include_hidden_filters(self) -> None:
        with IsolatedEnv("t1_a1_05") as env:
            base = run_cli(["probe", "--json"], env=env).assert_ok().json()
            with_hidden = run_cli(["probe", "--json", "--include-hidden"], env=env).assert_ok().json()
            self.assertGreaterEqual(
                len(with_hidden.get("cli_commands", [])),
                len(base.get("cli_commands", [])),
            )
            cat_res = run_cli(["probe", "--json", "--category", "access"], env=env).assert_ok().json()
            cat_cmds = cat_res.get("cli_commands", [])
            self.assertGreater(len(cat_cmds), 0)
            for cmd in cat_cmds:
                self.assertEqual(str(cmd.get("category")).lower(), "access")

    @e2e_meta(tier=1, feature="F5", area="A1", milestone="M4", test_id="T1-A1-06")
    def test_tools_schemas_json_include_capability_map_backcompat(self) -> None:
        with IsolatedEnv("t1_a1_06") as env:
            r1 = run_cli(["tools", "--schemas-json", "--include-capability-map"], env=env).assert_ok().json()
            r2 = run_cli(["tools", "--schemas-json", "--include-capability-map"], env=env).assert_ok().json()
            for key in ("version", "tools", "boot_tools", "cli_commands", "boot_schema_count"):
                self.assertIn(key, r1)
            self.assertEqual(r1, r2)
            self.assertTrue(
                "capability_map" in r1 or "summary" in r1,
                "Expected capability_map or summary metadata with --include-capability-map",
            )
