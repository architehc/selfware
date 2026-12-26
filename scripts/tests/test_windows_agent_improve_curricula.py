#!/usr/bin/env python3
"""Hermetic stdlib-only unit tests for ``scripts/windows_agent_improve/``."""

from __future__ import annotations

import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

TESTS_DIR = Path(__file__).resolve().parent
SCRIPTS_DIR = TESTS_DIR.parent
IMPROVE_DIR = SCRIPTS_DIR / "windows_agent_improve"
if str(IMPROVE_DIR) not in sys.path:
    sys.path.insert(0, str(IMPROVE_DIR))

import contract  # noqa: E402
import improve_functiongemma_agent  # noqa: E402
import improve_lfm3_omni_agent  # noqa: E402
import improve_lfm3_slq_agent  # noqa: E402


class TestWindowsAgentImproveContract(unittest.TestCase):
    def test_row_defaults_to_synthetic_unmeasured_honesty_contract(self) -> None:
        sample = contract.row(
            agent="lfm3_slq",
            stage="unit_test",
            split="train",
            messages=[
                {"role": "user", "content": "Reply with 391."},
                {"role": "assistant", "content": "391"},
            ],
            rejected="17 * 23 = 391</think>391",
            notes="synthetic unit check",
        )
        self.assertIs(sample["measured"], False)
        self.assertIs(sample["sha256_verified"], False)
        self.assertEqual(sample["honesty_level"], "synthetic")
        self.assertEqual(sample["label_source"], contract.LABEL_SOURCE)
        contract.assert_row_safe(sample)
        self.assertEqual(contract.assert_curriculum([sample]), 1)

    def test_assert_row_safe_rejects_measured_or_sha256_claims_and_empty_curriculum(self) -> None:
        base = contract.row(
            agent="functiongemma",
            stage="s",
            split="train",
            messages=[{"role": "user", "content": "ok"}, {"role": "assistant", "content": "ok"}],
            notes="n",
        )

        claimed_measured = dict(base, measured=True)
        with self.assertRaisesRegex(ValueError, "measured"):
            contract.assert_row_safe(claimed_measured)

        claimed_sha = dict(base, sha256_verified=True)
        with self.assertRaisesRegex(ValueError, "sha256_verified"):
            contract.assert_row_safe(claimed_sha)

        with self.assertRaisesRegex(ValueError, "empty"):
            contract.assert_curriculum([])

    def test_assert_row_safe_rejects_redacted_and_forbidden_positive_markers(self) -> None:
        # `<redacted>` anywhere in the row (even notes/rejected) must fail closed.
        redacted_in_notes = contract.row(
            agent="lfm3_slq",
            stage="s",
            split="train",
            messages=[{"role": "user", "content": "hi"}, {"role": "assistant", "content": "ok"}],
            notes='schema had "type": "<redacted>"',
        )
        with self.assertRaisesRegex(ValueError, "redacted"):
            contract.assert_row_safe(redacted_in_notes)

        # Forbidden positive markers inside chosen `messages` must all be rejected:
        for forbidden in ("<redacted>", "<think>", "</think>", "HTTP 422", "单纯"):
            with self.subTest(forbidden=forbidden):
                bad = contract.row(
                    agent="functiongemma",
                    stage="bad_positive",
                    split="train",
                    messages=[
                        {"role": "user", "content": "Run check."},
                        {"role": "assistant", "content": f"output: {forbidden}"},
                    ],
                    notes="must fail",
                )
                with self.assertRaises(ValueError):
                    contract.assert_row_safe(bad)

    def test_schema_types_are_replayable_detects_nested_redacted_types(self) -> None:
        clean_tools = [
            {
                "type": "function",
                "function": {
                    "name": "shell_exec",
                    "parameters": {
                        "type": "object",
                        "properties": {
                            "command": {"type": "string"},
                            "env": {
                                "type": "object",
                                "additionalProperties": {"type": "string"},
                            },
                        },
                        "required": ["command"],
                    },
                },
            },
            {
                "type": "function",
                "function": {
                    "name": "http_request",
                    "parameters": {
                        "type": "object",
                        "properties": {
                            "url": {"type": "string"},
                            "headers": {
                                "type": "object",
                                "additionalProperties": {"type": "string"},
                            },
                        },
                    },
                },
            },
        ]
        self.assertTrue(contract.schema_types_are_replayable(clean_tools))

        corrupted_tools = json.loads(json.dumps(clean_tools))
        corrupted_tools[0]["function"]["parameters"]["properties"]["env"]["type"] = "<redacted>"
        self.assertFalse(contract.schema_types_are_replayable(corrupted_tools))

        corrupted_nested = json.loads(json.dumps(clean_tools))
        corrupted_nested[1]["function"]["parameters"]["properties"]["headers"][
            "additionalProperties"
        ]["type"] = "<redacted>"
        self.assertFalse(contract.schema_types_are_replayable(corrupted_nested))

    def test_cuda_completion_is_usable_rejects_zero_tokens_empty_and_garbled_token(self) -> None:
        self.assertFalse(contract.cuda_completion_is_usable({"completion_tokens": 0}, "391"))
        self.assertFalse(contract.cuda_completion_is_usable({"completion_tokens": 0}, ""))
        self.assertFalse(contract.cuda_completion_is_usable({"completion_tokens": 12}, ""))
        self.assertFalse(
            contract.cuda_completion_is_usable({"completion_tokens": 8}, "单纯单纯")
        )
        self.assertTrue(
            contract.cuda_completion_is_usable({"completion_tokens": 4}, "SELFWARE_BENCH_OK")
        )


class TestWindowsAgentImproveCurriculaScripts(unittest.TestCase):
    def test_in_process_curricula_and_gates_validate_cleanly(self) -> None:
        specs = [
            (improve_lfm3_slq_agent, "lfm3_slq", 6),
            (improve_lfm3_omni_agent, "lfm3_omni", 5),
            (improve_functiongemma_agent, "functiongemma", 7),
        ]
        for mod, expected_agent, expected_min_rows in specs:
            with self.subTest(agent=expected_agent):
                rows = mod.curriculum()
                self.assertGreaterEqual(len(rows), expected_min_rows)
                self.assertEqual(contract.assert_curriculum(rows), len(rows))
                for item in rows:
                    self.assertEqual(item["agent"], expected_agent)
                    self.assertIs(item["measured"], False)
                    self.assertIs(item["sha256_verified"], False)
                gates = mod.gates()
                self.assertEqual(gates["agent"], expected_agent)

    def test_cli_self_check_plan_and_write_for_all_three_curricula(self) -> None:
        scripts = [
            (
                IMPROVE_DIR / "improve_lfm3_slq_agent.py",
                "lfm3_slq",
                "lfm3_slq_curriculum.jsonl",
                None,
            ),
            (
                IMPROVE_DIR / "improve_lfm3_omni_agent.py",
                "lfm3_omni",
                "lfm3_omni_curriculum.jsonl",
                "lfm3_omni_holdout_notes.jsonl",
            ),
            (
                IMPROVE_DIR / "improve_functiongemma_agent.py",
                "functiongemma",
                "functiongemma_curriculum.jsonl",
                "functiongemma_holdout_eval_only.jsonl",
            ),
        ]

        with tempfile.TemporaryDirectory() as tmp_dir:
            out_dir = Path(tmp_dir)
            for script_path, agent_name, expected_filename, holdout_filename in scripts:
                with self.subTest(script=script_path.name):
                    # 1. --self-check
                    chk = subprocess.run(
                        [sys.executable, str(script_path), "--self-check"],
                        capture_output=True,
                        text=True,
                        check=True,
                    )
                    self.assertIn(f"{agent_name} curriculum rows", chk.stdout)
                    self.assertIn("safe", chk.stdout)

                    # 2. --plan
                    plan = subprocess.run(
                        [sys.executable, str(script_path), "--plan"],
                        capture_output=True,
                        text=True,
                        check=True,
                    )
                    parsed_plan = json.loads(plan.stdout)
                    self.assertEqual(parsed_plan["gates"]["agent"], agent_name)
                    self.assertGreater(parsed_plan["rows"], 0)

                    # 3. --write into TemporaryDirectory (train split + optional isolated holdout split)
                    target_subdir = out_dir / agent_name
                    written = subprocess.run(
                        [sys.executable, str(script_path), "--write", str(target_subdir)],
                        capture_output=True,
                        text=True,
                        check=True,
                    )
                    jsonl_path = target_subdir / expected_filename
                    self.assertTrue(jsonl_path.is_file(), f"missing {jsonl_path}: {written.stdout}")

                    raw_bytes = jsonl_path.read_bytes()
                    self.assertFalse(
                        raw_bytes.startswith(b"\xef\xbb\xbf"),
                        "curriculum JSONL must be BOM-free UTF-8",
                    )
                    lines = [
                        json.loads(line)
                        for line in raw_bytes.decode("utf-8").splitlines()
                        if line.strip()
                    ]
                    for train_row in lines:
                        self.assertEqual(train_row.get("split"), "train")
                    self.assertEqual(contract.assert_curriculum(lines), len(lines))

                    holdout_lines = []
                    if holdout_filename is not None:
                        holdout_path = target_subdir / holdout_filename
                        self.assertTrue(holdout_path.is_file(), f"missing {holdout_path}")
                        holdout_lines = [
                            json.loads(line)
                            for line in holdout_path.read_text(encoding="utf-8").splitlines()
                            if line.strip()
                        ]
                        for ho_row in holdout_lines:
                            self.assertNotEqual(ho_row.get("split"), "train")
                        self.assertEqual(contract.assert_curriculum(holdout_lines), len(holdout_lines))

                    self.assertEqual(len(lines) + len(holdout_lines), parsed_plan["rows"])


if __name__ == "__main__":
    unittest.main()
