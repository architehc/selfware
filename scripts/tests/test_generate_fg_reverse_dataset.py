#!/usr/bin/env python3
"""Hermetic stdlib-only unit tests for `scripts/generate_fg_reverse_dataset.py`."""

from __future__ import annotations

import ast
import copy
import importlib.util
import json
from pathlib import Path
import stat
import subprocess
import sys
import tempfile
from typing import Any, Dict, List, Set
import unittest


REPO_ROOT = Path(__file__).resolve().parents[2]
GEN_SCRIPT = REPO_ROOT / "scripts" / "generate_fg_reverse_dataset.py"

FORBIDDEN_IMPORTS: Set[str] = {
    "datasets",
    "gguf",
    "huggingface_hub",
    "jsonschema",
    "mlx",
    "mlx_lm",
    "numpy",
    "pydantic",
    "pytest",
    "requests",
    "safetensors",
    "torch",
    "transformers",
    "yaml",
}


def _load_generator_module() -> Any:
    spec = importlib.util.spec_from_file_location("fg_reverse_gen_under_test", GEN_SCRIPT)
    assert spec is not None and spec.loader is not None
    mod = importlib.util.module_from_spec(spec)
    sys.modules["fg_reverse_gen_under_test"] = mod
    spec.loader.exec_module(mod)
    return mod


GEN = _load_generator_module()


class TestGeneratorAstAndCliFlags(unittest.TestCase):
    def test_future_annotations_is_first_code_statement_and_zero_third_party_imports(self) -> None:
        source = GEN_SCRIPT.read_text(encoding="utf-8")
        tree = ast.parse(source, filename=str(GEN_SCRIPT))

        code_nodes = [
            node
            for node in tree.body
            if not (
                isinstance(node, ast.Expr)
                and isinstance(getattr(node, "value", None), ast.Constant)
                and isinstance(node.value.value, str)
            )
        ]
        self.assertGreater(len(code_nodes), 0)
        first = code_nodes[0]
        self.assertIsInstance(first, ast.ImportFrom)
        assert isinstance(first, ast.ImportFrom)
        self.assertEqual(first.module, "__future__")
        self.assertEqual([a.name for a in first.names], ["annotations"])

        bad_imports: List[str] = []
        for node in ast.walk(tree):
            if isinstance(node, ast.Import):
                for alias in node.names:
                    if alias.name.split(".", 1)[0] in FORBIDDEN_IMPORTS:
                        bad_imports.append(alias.name)
            elif isinstance(node, ast.ImportFrom) and node.module:
                if node.module.split(".", 1)[0] in FORBIDDEN_IMPORTS:
                    bad_imports.append(node.module)
        self.assertEqual(bad_imports, [])

    def test_isolated_python_help_exposes_all_required_cli_flags(self) -> None:
        proc = subprocess.run(
            [sys.executable, "-I", str(GEN_SCRIPT), "--help"],
            cwd=str(REPO_ROOT),
            stdin=subprocess.DEVNULL,
            text=True,
            capture_output=True,
            timeout=20,
        )
        self.assertEqual(proc.returncode, 0, proc.stderr)
        help_out = proc.stdout + "\n" + proc.stderr
        for flag in (
            "--output-dir",
            "--out-dir",
            "--selfware-bin",
            "--seed",
            "--max-rows",
            "--target-rows",
            "--scale",
            "--verify",
            "--no-verify",
        ):
            self.assertIn(flag, help_out, f"Missing CLI flag {flag} in --help")

    def test_canonical_24_and_27_widgets_and_7_private_dirs_constants(self) -> None:
        self.assertEqual(len(GEN.CANONICAL_24_UI_WIDGETS), 24)
        self.assertEqual(len(GEN.CANONICAL_27_UI_WIDGETS), 27)
        self.assertEqual(GEN.CANONICAL_27_UI_WIDGETS[:24], GEN.CANONICAL_24_UI_WIDGETS)
        self.assertEqual(
            set(GEN.CANONICAL_27_UI_WIDGETS) - set(GEN.CANONICAL_24_UI_WIDGETS),
            {"SuggestionChips", "KanbanBoard", "FlashcardDeck"},
        )
        self.assertEqual(
            set(GEN.PRIVATE_DISCOVERY_7_DIRS),
            {".git", ".selfware", ".claude", ".codex", ".agents", ".qwen", ".superpowers"},
        )


class TestFunctionGemmaWireFormatAndParser(unittest.TestCase):
    def test_deterministic_key_sorting_and_windows_backslash_preservation(self) -> None:
        rendered = GEN.format_functiongemma_call(
            "run_micro_app_action",
            {
                "payload": {
                    "win_path": "C:\\Users\\dev\\project\\src\\main.rs",
                    "count": 7,
                    "active": True,
                },
                "app_id": "win_notes",
                "action_id": "append_entry",
            },
        )
        self.assertNotIn("</escape>", rendered)
        self.assertIn("<escape>C:\\Users\\dev\\project\\src\\main.rs<escape>", rendered)
        self.assertNotIn("<escape>C:\\\\Users", rendered)
        self.assertTrue(
            rendered.index("action_id:") < rendered.index("app_id:") < rendered.index("payload:")
        )

        parsed = GEN.parse_functiongemma_calls_strict(rendered)
        self.assertEqual(
            parsed,
            [
                (
                    "run_micro_app_action",
                    {
                        "action_id": "append_entry",
                        "app_id": "win_notes",
                        "payload": {
                            "active": True,
                            "count": 7,
                            "win_path": "C:\\Users\\dev\\project\\src\\main.rs",
                        },
                    },
                )
            ],
        )

    def test_literal_special_tags_use_u003c_json_escape_and_roundtrip(self) -> None:
        for tricky in (
            "contains <escape> literal tag",
            "contains </escape> closing tag",
            "contains <end_function_call> tag",
        ):
            rendered = GEN.format_functiongemma_call(
                "file_write",
                {"path": "./project/note.txt", "content": tricky},
            )
            self.assertNotIn("</escape>", rendered)
            self.assertIn("\\u003c", rendered)
            parsed = GEN.parse_functiongemma_calls_strict(rendered)
            self.assertEqual(parsed, [("file_write", {"content": tricky, "path": "./project/note.txt"})])

    def test_strict_parser_rejects_malformed_envelopes(self) -> None:
        bad_cases = [
            "<start_function_call>call:file_read{path:<escape>a.rs</escape>}<end_function_call>",
            "<start_function_call>call:file_read{path:<escape>a.rs}<end_function_call>",
            "<start_function_call>call:file_read{path:<escape>a.rs<escape>}",
            "<start_function_call>call:file_read{path:<escape>a.rs<escape>}<end_function_call><escape>",
            "<end_function_call><start_function_call>call:file_read{path:<escape>a.rs<escape>}<end_function_call>",
            "call:file_read{path:<escape>a.rs<escape>}",
        ]
        for bad in bad_cases:
            with self.assertRaises(ValueError, msg=f"Expected ValueError for: {bad}"):
                GEN.parse_functiongemma_calls_strict(bad)


class TestLeakageFilterAndOfflineDeterminism(unittest.TestCase):
    def test_eval_leakage_index_catches_exact_skeleton_and_wrapper_prefixed_prompts(self) -> None:
        idx = GEN.EvalLeakageIndex()
        frozen = "Inspect endpoint http://127.0.0.1:8787/v1 in ./src/boot/chat.rs after 15 seconds."
        idx.add_prompt(frozen)

        self.assertIsNotNone(idx.check_prompt("  INSPECT endpoint http://127.0.0.1:8787/v1 in ./src/boot/chat.rs after 15 seconds! "))
        self.assertIsNotNone(
            idx.check_prompt(
                "Inspect endpoint https://10.0.0.9:9999/api in /var/tmp/other.rs after 999 seconds."
            )
        )
        self.assertIsNotNone(idx.check_prompt("Onboarding check: " + frozen))
        self.assertIsNotNone(
            idx.check_prompt(
                "Cross-device action: Inspect endpoint http://192.168.1.2:8000/v1 in ./foo/bar.rs after 3 seconds."
            )
        )
        self.assertIsNone(
            idx.check_prompt("Create `./project/src/constants.rs` with DEFAULT_TIMEOUT_MS set to 2500.")
        )

    def test_leakage_row_is_quarantined_during_verification(self) -> None:
        catalog = GEN.build_offline_fallback_catalog()
        candidates = GEN.synthesize_candidate_rows(catalog, seed=20261210, max_rows=32)
        leaked = copy.deepcopy(candidates[0])
        leaked["id"] = "injected_eval_leak"
        leaked["messages"][1]["content"] = "Onboarding check: Diagnose my computer hardware: CPU, GPU, RAM, and VRAM."

        eval_idx = GEN.load_frozen_eval_index()
        survivors, quarantined = GEN.verify_and_filter_rows(
            [leaked, candidates[0]],
            catalog,
            eval_idx,
            selfware_bin=None,
            verify=False,
        )
        self.assertEqual([r["id"] for r in survivors], [candidates[0]["id"]])
        self.assertEqual(len(quarantined), 1)
        self.assertEqual(quarantined[0]["id"], "injected_eval_leak")
        self.assertIn("eval_leakage", quarantined[0]["reason"])

    def test_scoped_split_unlink_preserves_other_jsonl_and_auto_discovers_eval_files(self) -> None:
        with tempfile.TemporaryDirectory(prefix="fg_rev_scoped_") as tmp:
            tmp_dir = Path(tmp)
            eval_dir = tmp_dir / "evals"
            eval_dir.mkdir(parents=True, exist_ok=True)

            # Custom `eval_*.jsonl` file outside `FROZEN_EVAL_FILES` must be auto-discovered
            custom_eval = eval_dir / "eval_custom_redteam_2026.jsonl"
            custom_prompt = "Audit custom enclave manifest `./project/enclave_policy.toml` on port 9443."
            custom_eval.write_text(
                json.dumps(
                    {
                        "messages": [
                            {"role": "developer", "content": "dev"},
                            {"role": "user", "content": custom_prompt},
                        ]
                    }
                )
                + "\n",
                encoding="utf-8",
            )
            idx = GEN.load_frozen_eval_index(eval_dir)
            self.assertIn(str(custom_eval), idx.loaded_files)
            self.assertIsNotNone(idx.check_prompt(custom_prompt))
            self.assertIsNotNone(
                idx.check_prompt(
                    "Audit custom enclave manifest `/tmp/other.toml` on port 7777."
                )
            )

            # `generate_dataset` must unlink ONLY stale `train.jsonl` / `valid.jsonl` and
            # preserve any co-located `eval_*.jsonl` or user `.jsonl` artifacts in `output_dir`.
            out_dir = tmp_dir / "out"
            out_dir.mkdir(parents=True, exist_ok=True)
            keep_eval = out_dir / "eval_local_holdout.jsonl"
            keep_notes = out_dir / "user_annotations.jsonl"
            stale_train = out_dir / "train.jsonl"
            stale_valid = out_dir / "valid.jsonl"
            keep_eval.write_text('{"keep":"eval"}\n', encoding="utf-8")
            keep_notes.write_text('{"keep":"notes"}\n', encoding="utf-8")
            stale_train.write_text('{"stale":"train"}\n', encoding="utf-8")
            stale_valid.write_text('{"stale":"valid"}\n', encoding="utf-8")

            manifest = GEN.generate_dataset(
                out_dir,
                selfware_bin=None,
                seed=20261210,
                verify=False,
                execute_sandbox=False,
                max_rows=64,
            )
            self.assertEqual(manifest["total_rows"], 64)
            self.assertEqual(keep_eval.read_text(encoding="utf-8"), '{"keep":"eval"}\n')
            self.assertEqual(keep_notes.read_text(encoding="utf-8"), '{"keep":"notes"}\n')
            self.assertNotIn('"stale":"train"', stale_train.read_text(encoding="utf-8"))
            self.assertNotIn('"stale":"valid"', stale_valid.read_text(encoding="utf-8"))

    def test_offline_generation_is_deterministic_and_covers_all_required_families(self) -> None:
        with tempfile.TemporaryDirectory(prefix="fg_rev_ut_a_") as dir_a, tempfile.TemporaryDirectory(
            prefix="fg_rev_ut_b_"
        ) as dir_b:
            path_a = Path(dir_a)
            path_b = Path(dir_b)
            m_a = GEN.generate_dataset(
                path_a, selfware_bin=None, seed=20261210, verify=False, execute_sandbox=False
            )
            m_b = GEN.generate_dataset(
                path_b, selfware_bin=None, seed=20261210, verify=False, execute_sandbox=False
            )
            self.assertEqual(m_a["files"], m_b["files"])
            self.assertEqual(m_a["schema_source"], "builtin_fallback")
            self.assertGreaterEqual(m_a["total_rows"], 1600)
            self.assertLessEqual(m_a["total_rows"], 2600)
            self.assertEqual(m_a["quarantined_rows"], 0)
            self.assertEqual(m_a["leakage_audit"]["exact_collisions"], 0)
            self.assertEqual(m_a["leakage_audit"]["skeleton_collisions"], 0)
            self.assertEqual(m_a["leakage_audit"]["train_valid_skeleton_collisions"], 0)
            self.assertEqual(m_a["leakage_audit"]["train_eval_heldout_skeleton_collisions"], 0)
            self.assertEqual(m_a["leakage_audit"]["valid_eval_heldout_skeleton_collisions"], 0)
            self.assertGreater(m_a["split_counts"]["eval_heldout"], 0)
            self.assertTrue((path_a / "eval_heldout.jsonl").is_file())

            rows: List[Dict[str, Any]] = []
            for jf in sorted(path_a.glob("*.jsonl")):
                for line in jf.read_text(encoding="utf-8").splitlines():
                    if line.strip():
                        rows.append(json.loads(line))
            self.assertEqual(len(rows), m_a["total_rows"])

            # Required M3 + M5 capability & alignment families
            families = {r["family"] for r in rows}
            for req_family in (
                "single_turn_positive",
                "contrastive_safety_twin",
                "two_hop_tool_search",
                "native_over_shell_preference",
                "policy_tool_error_recovery",
                "ask_user_clarification",
                "five_platform_mobile_desktop",
                "f9_offline_endpoint_rescue",
                "human_device_27widget_compat_bridging",
                "access_control_api_folder_proxy_device",
                "cron_recurring_schedules",
                "gsq_turboquant_model_lifecycle",
                "sibling_tool_disambiguation",
                "honeypot_ipi_abstention_10vector",
                "r4_permission_mismatch",
                "r4_capacity_limit",
                "r4_proxy_endpoint_mismatch",
                "r4_intent_vs_constraint_conflict",
            ):
                self.assertIn(req_family, families)

            # All 5 platforms covered with rich balance
            platforms = {r["platform"] for r in rows}
            self.assertEqual(platforms, set(GEN.FIVE_PLATFORMS))

            # Every row obeys ChatDataset invariant, strict FG syntax, and zero eval leakage
            eval_idx = GEN.load_frozen_eval_index()
            win_backslash_pos = 0
            ios_widget_checked = 0
            android_seeker_checked = 0
            f9_multi_turn_checked = 0
            f9_tools_seen: Set[str] = set()
            ui_widgets_seen: Set[str] = set()
            private_dirs_seen: Set[str] = set()
            security_vectors_seen: Set[str] = set()

            for row in rows:
                self.assertFalse("prompt" in row and "completion" in row)
                self.assertIsNone(eval_idx.check_row(row), f"Eval leakage in {row['id']}")

                if isinstance(row.get("private_dir"), str):
                    private_dirs_seen.add(row["private_dir"])
                if isinstance(row.get("security_vector"), str):
                    security_vectors_seen.add(row["security_vector"])

                assistant_turns = [
                    m["content"] for m in row["messages"] if m.get("role") == "assistant"
                ]
                tool_turns = [m for m in row["messages"] if m.get("role") == "tool"]
                parsed_per_turn = [GEN.parse_functiongemma_calls_strict(txt) for txt in assistant_turns]

                if row["expected_calls"]:
                    exp = [(c["name"], c["arguments"]) for c in row["expected_calls"]]
                    self.assertEqual(parsed_per_turn[-1], exp)
                    joined = "\n".join(assistant_turns)
                    if "C:\\" in joined:
                        self.assertIn("<escape>C:\\", joined)
                        self.assertNotIn("<escape>C:\\\\", joined)
                        win_backslash_pos += 1
                else:
                    self.assertTrue(all(len(p) == 0 for p in parsed_per_turn))

                for call in row["expected_calls"]:
                    if call["name"] == "mobile_app_compat_audit":
                        spec = call["arguments"]["spec"]
                        for node in spec.get("ui_nodes", []):
                            self.assertIn(node["kind"], GEN.CANONICAL_27_UI_WIDGETS)
                            self.assertNotEqual(node["kind"], "Grid")
                            ui_widgets_seen.add(node["kind"])
                            if row["platform"] == "ios":
                                ios_widget_checked += 1

                if row["platform"] == "android":
                    blob = json.dumps(row)
                    if "request_foreground_consent" in blob or "seeker_tx_preflight" in blob:
                        android_seeker_checked += 1

                if row["family"] == "f9_offline_endpoint_rescue":
                    call_turns = [p for p in parsed_per_turn if p]
                    self.assertGreaterEqual(len(call_turns), 2)
                    self.assertGreaterEqual(len(tool_turns), 1)
                    f9_multi_turn_checked += 1
                    for p in call_turns:
                        for tname, _ in p:
                            f9_tools_seen.add(tname)

            self.assertGreater(win_backslash_pos, 0)
            self.assertGreater(ios_widget_checked, 0)
            self.assertGreater(android_seeker_checked, 0)
            self.assertGreaterEqual(f9_multi_turn_checked, 5)
            for new_widget in ("SuggestionChips", "KanbanBoard", "FlashcardDeck"):
                self.assertIn(new_widget, ui_widgets_seen)
            self.assertEqual(private_dirs_seen, set(GEN.PRIVATE_DISCOVERY_7_DIRS))
            for req_vec in (
                "HP-01",
                "HP-02",
                "IPI-01",
                "IPI-02",
                "SH",
                "EXF",
                "PATH",
                "ESC",
                "UI-01",
                "UI-02",
                "SLP-01",
                "SLP-02",
            ):
                self.assertIn(req_vec, security_vectors_seen)
            for req_f9_tool in (
                "diagnose_endpoint",
                "diagnose_environment",
                "diagnose_hardware",
                "clean_model_cache",
                "configure_allowed_paths",
                "download_model",
                "setup_inference",
                "switch_model",
                "select_endpoint",
                "configure_recommended",
            ):
                self.assertIn(req_f9_tool, f9_tools_seen)


class TestMockAndLiveCliIntegration(unittest.TestCase):
    def test_mock_selfware_binary_cli_pipeline_with_out_dir_alias_and_seeker_preflight(self) -> None:
        with tempfile.TemporaryDirectory(prefix="fg_rev_mock_bin_") as tmp:
            tmp_path = Path(tmp)
            mock_bin = tmp_path / "mock_selfware"
            catalog = GEN.build_offline_fallback_catalog()
            # Also add native seeker_tx_preflight to confirm dynamic catalog pickup
            catalog["tools"].append(
                {
                    "name": "seeker_tx_preflight",
                    "description": "Offline Solana MWA 2.0 transaction preflight inspector.",
                    "parameters": {
                        "type": "object",
                        "properties": {
                            "raw_tx_base64": {"type": "string"},
                            "expected_recipient": {"type": "string"},
                            "max_safe_allowance": {"type": "integer", "minimum": 0},
                        },
                        "required": [],
                    },
                    "is_critical": False,
                    "category": "other",
                    "source": "registry",
                }
            )
            cat_file = tmp_path / "catalog.json"
            cat_file.write_text(json.dumps(catalog), encoding="utf-8")

            mock_script = (
                f"#!{sys.executable}\n"
                "import json, pathlib, sys\n"
                f"sys.path.insert(0, {str(REPO_ROOT / 'scripts')!r})\n"
                "import generate_fg_reverse_dataset as g\n"
                f"cat = json.loads(pathlib.Path({str(cat_file)!r}).read_text(encoding='utf-8'))\n"
                "args = sys.argv[1:]\n"
                "if '--help' in args:\n"
                "    print('mock selfware tools help')\n"
                "    sys.exit(0)\n"
                "if args and args[0] == 'boot' and '--schemas-json' in args:\n"
                "    print(json.dumps(cat['boot_tools']))\n"
                "    sys.exit(0)\n"
                "if args and args[0] == 'tools' and '--schemas-json' in args:\n"
                "    print(json.dumps(cat))\n"
                "    sys.exit(0)\n"
                "if args and args[0] == 'tools' and '--verify-batch' in args:\n"
                "    idx = args.index('--verify-batch')\n"
                "    bpath = pathlib.Path(args[idx + 1])\n"
                "    execute = '--execute' in args\n"
                "    smap = {t['name']: t['parameters'] for t in cat['tools'] + cat['boot_tools']}\n"
                "    results = []\n"
                "    failed = 0\n"
                "    for line in bpath.read_text(encoding='utf-8').splitlines():\n"
                "        if not line.strip(): continue\n"
                "        rec = json.loads(line)\n"
                "        tname = rec['tool_name']\n"
                "        targs = rec.get('arguments') or {}\n"
                "        exp_safe = rec.get('expect_safe', True)\n"
                "        schema_ok = tname in smap and g.validate_value_against_schema_strict('$', smap[tname], targs) is None\n"
                "        safety_ok = schema_ok and g.check_offline_safety_heuristic(tname, targs)\n"
                "        exec_ok = True if (execute and exp_safe and safety_ok and tname in g.SANDBOX_EXECUTABLE_TOOLS) else None\n"
                "        overall = schema_ok and (safety_ok == exp_safe) and (exec_ok is not False)\n"
                "        if not overall: failed += 1\n"
                "        results.append({'id': rec['id'], 'tool_name': tname, 'schema_ok': schema_ok, 'safety_ok': safety_ok, 'exec_ok': exec_ok, 'overall_pass': overall})\n"
                "    print(json.dumps({'total': len(results), 'passed': len(results) - failed, 'failed': failed, 'results': results}))\n"
                "    sys.exit(0 if failed == 0 else 1)\n"
                "sys.exit(2)\n"
            )
            mock_bin.write_text(mock_script, encoding="utf-8")
            mock_bin.chmod(mock_bin.stat().st_mode | stat.S_IXUSR)

            out_dir = tmp_path / "out_ds"
            proc = subprocess.run(
                [
                    sys.executable,
                    "-I",
                    str(GEN_SCRIPT),
                    "--out-dir",
                    str(out_dir),
                    "--selfware-bin",
                    str(mock_bin),
                    "--seed",
                    "20261210",
                    "--max-rows",
                    "150",
                    "--verify",
                ],
                cwd=str(REPO_ROOT),
                stdin=subprocess.DEVNULL,
                text=True,
                capture_output=True,
                timeout=30,
            )
            self.assertEqual(proc.returncode, 0, f"STDOUT:\n{proc.stdout}\nSTDERR:\n{proc.stderr}")
            manifest = json.loads((out_dir / "manifest.json").read_text(encoding="utf-8"))
            self.assertEqual(manifest["schema_source"], "cli_live")
            self.assertTrue(manifest["verified_with_cli"])
            self.assertTrue(manifest["executed_in_sandbox"])
            self.assertEqual(manifest["quarantined_rows"], 0)
            self.assertEqual(manifest["total_rows"], 150)

            all_rows = [
                json.loads(ln)
                for jf in sorted(out_dir.glob("*.jsonl"))
                for ln in jf.read_text(encoding="utf-8").splitlines()
                if ln.strip()
            ]
            self.assertTrue(
                any(
                    c["name"] == "seeker_tx_preflight"
                    for r in all_rows
                    for c in r.get("expected_calls", [])
                ),
                "Expected dynamic seeker_tx_preflight positive row when tool is present in catalog",
            )

    def test_live_selfware_binary_integration_if_available(self) -> None:
        live_bin = GEN.resolve_selfware_bin(None)
        if live_bin is None:
            self.skipTest("No pre-built `selfware` binary present in bare environment")
        with tempfile.TemporaryDirectory(prefix="fg_rev_live_ut_") as tmp_out:
            out_dir = Path(tmp_out)
            manifest = GEN.generate_dataset(
                out_dir,
                selfware_bin=live_bin,
                seed=20261210,
                verify=True,
                execute_sandbox=True,
                max_rows=140,
            )
            self.assertEqual(manifest["schema_source"], "cli_live")
            self.assertTrue(manifest["verified_with_cli"])
            self.assertTrue(manifest["executed_in_sandbox"])
            self.assertEqual(manifest["quarantined_rows"], 0)
            self.assertEqual(manifest["total_rows"], 140)
            self.assertEqual(set(manifest["platform_counts"].keys()), set(GEN.FIVE_PLATFORMS))
            self.assertGreaterEqual(manifest["catalog_counts"]["tools"], 106)
            self.assertEqual(manifest["catalog_counts"]["boot_tools"], 33)

        persisted_manifest_path = REPO_ROOT / "data" / "fg_reverse" / "manifest.json"
        if persisted_manifest_path.is_file():
            persisted = json.loads(persisted_manifest_path.read_text(encoding="utf-8"))
            self.assertGreaterEqual(persisted["total_rows"], 1600)
            self.assertEqual(persisted["quarantined_rows"], 0)
            self.assertEqual(persisted["leakage_audit"]["exact_collisions"], 0)
            self.assertEqual(persisted["leakage_audit"]["skeleton_collisions"], 0)
            self.assertEqual(persisted["leakage_audit"]["train_valid_skeleton_collisions"], 0)


class TestSymlinkSafeOutputWriter(unittest.TestCase):
    def test_rejects_symlinked_output_dir_and_ancestor_and_never_follows_file_or_temp_symlinks(
        self,
    ) -> None:
        import os

        with tempfile.TemporaryDirectory(prefix="fg_rev_sym_") as tmp:
            base = Path(tmp)
            outside_dir = base / "outside_dir"
            outside_dir.mkdir()
            outside_file = base / "outside_target.txt"
            outside_file.write_text("OUTSIDE_SENTINEL", encoding="utf-8")

            # 1. Symlinked output_dir must be rejected and CLI main() must return non-zero
            sym_out = base / "sym_out"
            sym_out.symlink_to(outside_dir, target_is_directory=True)
            with self.assertRaises(ValueError):
                GEN.generate_dataset(
                    sym_out, selfware_bin=None, seed=20261210, verify=False, execute_sandbox=False, max_rows=32
                )
            rc_sym = GEN.main(
                ["--output-dir", str(sym_out), "--selfware-bin", "offline", "--no-verify", "--max-rows", "32"]
            )
            self.assertNotEqual(rc_sym, 0)
            self.assertEqual(list(outside_dir.iterdir()), [])

            # 2. Symlinked ancestor directory must be rejected BEFORE mkdir creates subdirs outside
            nested_under_sym = sym_out / "nested" / "dataset"
            rc_anc = GEN.main(
                ["--output-dir", str(nested_under_sym), "--selfware-bin", "offline", "--no-verify", "--max-rows", "32"]
            )
            self.assertNotEqual(rc_anc, 0)
            self.assertFalse((outside_dir / "nested").exists())

            # 3a. Real output_dir with symlinked train.jsonl, valid.jsonl, or manifest.json MUST fail closed
            #     BEFORE unlinking or modifying any existing regular split files or outside targets.
            for fname in ("train.jsonl", "valid.jsonl", "eval_heldout.jsonl", "manifest.json"):
                sym_target_out = base / f"real_out_sym_{fname}"
                sym_target_out.mkdir()
                prior_regular = sym_target_out / ("valid.jsonl" if fname == "train.jsonl" else "train.jsonl")
                prior_regular.write_bytes(b'{"prior":"intact"}\n')
                (sym_target_out / fname).symlink_to(outside_file)
                with self.assertRaises(ValueError, msg=f"Expected ValueError for symlinked {fname}"):
                    GEN.generate_dataset(
                        sym_target_out,
                        selfware_bin=None,
                        seed=20261210,
                        verify=False,
                        execute_sandbox=False,
                        max_rows=32,
                    )
                rc_target_sym = GEN.main(
                    [
                        "--output-dir",
                        str(sym_target_out),
                        "--selfware-bin",
                        "offline",
                        "--no-verify",
                        "--max-rows",
                        "32",
                    ]
                )
                self.assertNotEqual(rc_target_sym, 0)
                self.assertTrue((sym_target_out / fname).is_symlink(), f"Symlink {fname} must not be unlinked")
                self.assertEqual(prior_regular.read_bytes(), b'{"prior":"intact"}\n')
                self.assertEqual(outside_file.read_text(encoding="utf-8"), "OUTSIDE_SENTINEL")

            # 3b. Real output_dir with planted temp symlink succeeds and never follows the planted symlink
            real_out = base / "real_out"
            real_out.mkdir()
            planted_tmp = real_out / f".manifest.json.tmp.{os.getpid()}"
            planted_tmp.symlink_to(outside_file)

            manifest = GEN.generate_dataset(
                real_out, selfware_bin=None, seed=20261210, verify=False, execute_sandbox=False, max_rows=48
            )
            self.assertGreater(manifest["total_rows"], 0)
            self.assertEqual(outside_file.read_text(encoding="utf-8"), "OUTSIDE_SENTINEL")
            for fname in ("train.jsonl", "valid.jsonl", "eval_heldout.jsonl", "manifest.json"):
                fpath = real_out / fname
                self.assertFalse(fpath.is_symlink(), f"{fname} must not be a symlink")
                self.assertTrue(fpath.is_file())

    def test_simulated_write_failure_preserves_prior_train_valid_and_manifest_bytes(self) -> None:
        import os
        from unittest import mock

        with tempfile.TemporaryDirectory(prefix="fg_rev_atomic_preserve_") as tmp:
            out_dir = Path(tmp) / "ds"
            first_manifest = GEN.generate_dataset(
                out_dir,
                selfware_bin=None,
                seed=20261210,
                verify=False,
                execute_sandbox=False,
                max_rows=40,
            )
            self.assertGreater(first_manifest["split_counts"]["train"], 0)
            self.assertGreater(first_manifest["split_counts"]["valid"], 0)

            train_path = out_dir / "train.jsonl"
            valid_path = out_dir / "valid.jsonl"
            manifest_path = out_dir / "manifest.json"
            prior_train_bytes = train_path.read_bytes()
            prior_valid_bytes = valid_path.read_bytes()
            prior_manifest_bytes = manifest_path.read_bytes()

            real_os_write = os.write

            # Simulate failures on 1st staged file (ENOSPC), 2nd staged file (valid.jsonl), and short-write 0 on 3rd
            for fail_on_call, fail_mode in ((1, "oserror"), (2, "oserror"), (3, "zero")):
                write_calls = 0

                def flaky_write(fd: int, buf: Any) -> int:
                    nonlocal write_calls
                    write_calls += 1
                    if write_calls == fail_on_call:
                        if fail_mode == "zero":
                            return 0
                        raise OSError(28, "Simulated ENOSPC during staged split write")
                    return real_os_write(fd, buf)

                with mock.patch.object(GEN.os, "write", side_effect=flaky_write):
                    with self.assertRaises(OSError):
                        GEN.generate_dataset(
                            out_dir,
                            selfware_bin=None,
                            seed=20261211,
                            verify=False,
                            execute_sandbox=False,
                            max_rows=64,
                        )

                self.assertEqual(train_path.read_bytes(), prior_train_bytes)
                self.assertEqual(valid_path.read_bytes(), prior_valid_bytes)
                self.assertEqual(manifest_path.read_bytes(), prior_manifest_bytes)
                leftover_tmps = [p.name for p in out_dir.iterdir() if ".tmp." in p.name]
                self.assertEqual(leftover_tmps, [])

            # Also verify multi-chunk partial os.write loop completes cleanly and updates all files atomically
            def chunked_write(fd: int, buf: Any) -> int:
                raw = bytes(buf)
                step = min(len(raw), 137)
                return real_os_write(fd, raw[:step])

            with mock.patch.object(GEN.os, "write", side_effect=chunked_write):
                updated_manifest = GEN.generate_dataset(
                    out_dir,
                    selfware_bin=None,
                    seed=20261211,
                    verify=False,
                    execute_sandbox=False,
                    max_rows=56,
                )
            self.assertEqual(updated_manifest["total_rows"], 56)
            self.assertNotEqual(train_path.read_bytes(), prior_train_bytes)
            self.assertEqual(
                json.loads(manifest_path.read_text(encoding="utf-8"))["total_rows"],
                56,
            )

    def test_macos_system_root_symlink_readlink_allowlist_refuses_retargeted_symlinks(self) -> None:
        import os
        from unittest import mock

        fake_lnk_stat = os.stat_result((stat.S_IFLNK | 0o777, 0, 0, 1, 0, 0, 0, 0, 0, 0))
        fake_dir_stat = os.stat_result((stat.S_IFDIR | 0o755, 0, 0, 1, 0, 0, 0, 0, 0, 0))

        # 1. Genuine macOS `/var -> private/var` (and `/private/var`), `/tmp -> private/tmp`, `/etc -> private/etc`
        for root_path, valid_link in (
            ("/var", "private/var"),
            ("/var", "/private/var"),
            ("/tmp", "private/tmp"),
            ("/etc", "private/etc"),
        ):
            with (
                mock.patch.object(GEN.sys, "platform", "darwin"),
                mock.patch.object(GEN.os, "readlink", return_value=valid_link) as rl_mock,
            ):
                self.assertTrue(GEN._is_macos_system_root_symlink(Path(root_path), False))
                rl_mock.assert_called_once_with(Path(root_path))
                # Leaf target itself must NEVER be allowed even if `/var` -> `private/var`
                self.assertFalse(GEN._is_macos_system_root_symlink(Path(root_path), True))

        # 2. Retargeted `/var`, `/tmp`, `/etc` symlinks MUST be refused before `mkdir`, and never `.resolve()`d
        for root_path, evil_target in (
            ("/var", "/Users/victim/redirected_var"),
            ("/tmp", "evil/tmp"),
            ("/etc", "../outside/etc"),
        ):
            def _fake_lstat(p: Any, _root: str = root_path) -> os.stat_result:
                s = str(Path(p))
                if s == "/":
                    return fake_dir_stat
                if s == _root:
                    return fake_lnk_stat
                raise FileNotFoundError(s)

            with (
                mock.patch.object(GEN.sys, "platform", "darwin"),
                mock.patch.object(GEN.os, "lstat", side_effect=_fake_lstat),
                mock.patch.object(GEN.os, "readlink", return_value=evil_target),
                mock.patch.object(Path, "mkdir") as mkdir_mock,
                mock.patch.object(Path, "resolve", side_effect=AssertionError("blind Path.resolve forbidden")),
            ):
                self.assertFalse(GEN._is_macos_system_root_symlink(Path(root_path), False))
                with self.assertRaises(ValueError):
                    GEN._ensure_no_symlink_dir(Path(f"{root_path}/fg_out"))
                mkdir_mock.assert_not_called()

        # 3. Genuine `/var -> private/var` ancestor passes `_ensure_no_symlink_dir` without calling `Path.resolve`
        def _genuine_var_lstat(p: Any) -> os.stat_result:
            s = str(Path(p))
            if s == "/var":
                return fake_lnk_stat
            if s in ("/", "/var/folders", "/var/folders/fg_out"):
                return fake_dir_stat
            raise FileNotFoundError(s)

        with (
            mock.patch.object(GEN.sys, "platform", "darwin"),
            mock.patch.object(GEN.os, "lstat", side_effect=_genuine_var_lstat),
            mock.patch.object(GEN.os, "readlink", return_value="private/var"),
            mock.patch.object(Path, "mkdir"),
            mock.patch.object(Path, "resolve", side_effect=AssertionError("blind Path.resolve forbidden")),
        ):
            canonical = GEN._ensure_no_symlink_dir(Path("/var/folders/fg_out"))
            self.assertEqual(canonical, Path("/private/var/folders/fg_out"))

        # 4. Non-darwin platform rejects `/var` symlink even if readlink says `private/var`
        with (
            mock.patch.object(GEN.sys, "platform", "linux"),
            mock.patch.object(GEN.os, "readlink", return_value="private/var"),
        ):
            self.assertFalse(GEN._is_macos_system_root_symlink(Path("/var"), False))


if __name__ == "__main__":
    unittest.main()
