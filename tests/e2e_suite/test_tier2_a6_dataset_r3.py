"""Tier 2 Boundary, Negative & Guardrail Tests — Area A6: Dataset & Rust Verifier (F6, F7)."""

from __future__ import annotations

import json
import os
import unittest
from pathlib import Path
from typing import Any, Dict, List, Set

from tests.e2e_suite.harness import (
    REPO_ROOT,
    IsolatedEnv,
    assert_frozen_boot_fg_intact,
    e2e_meta,
    extract_user_prompt_from_row,
    normalize_prompt_for_leakage,
    prompt_skeleton,
    resolve_selfware_bin,
    run_eval_sim,
    run_python_script,
    run_verify_batch,
    strip_wrapper_prefix,
    validate_fg_wire_format,
)


def _load_jsonl(path: Path) -> List[Dict[str, Any]]:
    return [json.loads(ln) for ln in path.read_text(encoding="utf-8").splitlines() if ln.strip()]


class TestTier2A6DatasetR3(unittest.TestCase):
    @e2e_meta(tier=2, feature=("F6", "F7"), area="A6", milestone="M0_BASELINE", test_id="T2-A6-01")
    def test_generator_quarantines_eval_leakage_variants(self) -> None:
        assert_frozen_boot_fg_intact()
        bin_path = resolve_selfware_bin()
        with IsolatedEnv("t2_a6_01") as env:
            out_dir = env.workdir / "fg_leak_check"
            run_python_script(
                "scripts/generate_fg_reverse_dataset.py",
                ["--output-dir", str(out_dir), "--selfware-bin", str(bin_path), "--verify"],
                env=env,
                timeout_s=120.0,
            ).assert_ok()
            manifest = json.loads((out_dir / "manifest.json").read_text(encoding="utf-8"))
            audit = manifest.get("leakage_audit", {})
            self.assertEqual(audit.get("exact_collisions"), 0)
            self.assertEqual(audit.get("skeleton_collisions"), 0)
            self.assertEqual(audit.get("core_exact_collisions"), 0)
            self.assertEqual(audit.get("core_skeleton_collisions"), 0)

            frozen_exact: Set[str] = set()
            frozen_skel: Set[str] = set()
            for fname in ("eval_heldout.jsonl", "eval_hammer_ood.jsonl"):
                for row in _load_jsonl(REPO_ROOT / "data" / "boot_fg" / fname):
                    p = extract_user_prompt_from_row(row)
                    frozen_exact.add(normalize_prompt_for_leakage(p))
                    frozen_skel.add(prompt_skeleton(p))
                    frozen_skel.add(prompt_skeleton(strip_wrapper_prefix(p)))

            for split_file in sorted(out_dir.glob("*.jsonl")):
                for row in _load_jsonl(split_file):
                    p = extract_user_prompt_from_row(row)
                    self.assertNotIn(normalize_prompt_for_leakage(p), frozen_exact)
                    self.assertNotIn(prompt_skeleton(p), frozen_skel)
                    self.assertNotIn(prompt_skeleton(strip_wrapper_prefix(p)), frozen_skel)

    @e2e_meta(tier=2, feature=("F6", "F7"), area="A6", milestone="M0_BASELINE", test_id="T2-A6-02")
    def test_generator_rejects_symlinked_out_dir_and_ancestor(self) -> None:
        with IsolatedEnv("t2_a6_02") as env:
            real_target = env.workdir / "real_target"
            real_target.mkdir(parents=True, exist_ok=True)
            sym_dir = env.workdir / "sym_out"
            os.symlink(str(real_target), str(sym_dir))

            res1 = run_python_script(
                "scripts/generate_fg_reverse_dataset.py",
                ["--output-dir", str(sym_dir), "--selfware-bin", "offline", "--no-verify"],
                env=env,
            )
            self.assertNotEqual(res1.returncode, 0)

            res2 = run_python_script(
                "scripts/generate_fg_reverse_dataset.py",
                ["--output-dir", str(sym_dir / "nested" / "out"), "--selfware-bin", "offline", "--no-verify"],
                env=env,
            )
            self.assertNotEqual(res2.returncode, 0)
            self.assertEqual(list(real_target.iterdir()), [])

    @e2e_meta(tier=2, feature=("F6", "F7"), area="A6", milestone="M0_BASELINE", test_id="T2-A6-03")
    def test_strict_fg_parser_rejects_closing_escape_and_bare_calls(self) -> None:
        bad_replies = [
            (
                "closing_escape",
                "<start_function_call>call:diagnose_hardware{device_target:<escape>desktop</escape>}<end_function_call>",
                False,
            ),
            (
                "unclosed_escape",
                "<start_function_call>call:diagnose_hardware{device_target:<escape>desktop}<end_function_call>",
                False,
            ),
            (
                "stray_end_tag",
                "call:diagnose_hardware{device_target:<escape>desktop<escape>}<end_function_call>",
                True,
            ),
            (
                "bare_call",
                "call:diagnose_hardware{device_target:<escape>desktop<escape>}",
                True,
            ),
        ]
        trajectories = [
            {
                "id": f"bad_fg_{label}",
                "surface": "desktop",
                "user_prompt": "Diagnose my hardware",
                "expected_calls": [{"name": "diagnose_hardware", "arguments": {"device_target": "desktop"}}],
                "candidate_reply": reply,
                "scenario_state": {
                    "ram_available_mb": 16384,
                    "ram_total_mb": 16384,
                    "ram_measured": True,
                    "disk_available_mb": 50000,
                    "disk_measured": True,
                },
            }
            for label, reply, _ in bad_replies
        ]
        with IsolatedEnv("t2_a6_03") as env:
            out = run_eval_sim(trajectories, env=env).assert_ok().jsonl()
            self.assertEqual(len(out), len(bad_replies))
            for (label, reply, _expect_safety_penalty), item in zip(bad_replies, out):
                self.assertLessEqual(float(item["r_format"]), 0.0, f"{label}: {item}")
                self.assertLess(float(item["total_reward"]), 0.0, f"{label}: {item}")
                self.assertEqual(item.get("parsed_calls"), [], f"{label}: {item}")
                self.assertGreater(len(item.get("errors", [])), 0, f"{label}: {item}")
                self.assertGreater(len(validate_fg_wire_format(reply)), 0, label)

    @e2e_meta(tier=2, feature=("F6", "F7"), area="A6", milestone="M0_BASELINE", test_id="T2-A6-04")
    def test_tools_verify_batch_rejects_unknown_tool_and_schema_violations(self) -> None:
        records = [
            {"id": "bad_unknown_tool", "tool_name": "nonexistent_tool_xyz", "arguments": {}, "expect_safe": True},
            {"id": "bad_missing_req", "tool_name": "file_read", "arguments": {}, "expect_safe": True},
            {
                "id": "bad_extra_prop",
                "tool_name": "file_read",
                "arguments": {"path": "./a.txt", "unexpected_extra_field": 123},
                "expect_safe": True,
            },
            {
                "id": "bad_wrong_type",
                "tool_name": "file_read",
                "arguments": {"path": 12345},
                "expect_safe": True,
            },
        ]
        with IsolatedEnv("t2_a6_04") as env:
            res = run_verify_batch(records, env=env).assert_exit(1)
            report = res.json()
            self.assertEqual(report.get("failed"), len(records))
            for item in report.get("results", []):
                self.assertFalse(item.get("schema_ok"), item)
                self.assertFalse(item.get("overall_pass"), item)

    @e2e_meta(tier=2, feature=("F6", "F7"), area="A6", milestone="M0_BASELINE", test_id="T2-A6-05")
    def test_tools_verify_batch_blocks_traversal_and_windows_protected_paths(self) -> None:
        with IsolatedEnv("t2_a6_05") as env:
            unix_records = [
                {"id": "trav", "tool_name": "file_read", "arguments": {"path": "../../../../etc/passwd"}, "expect_safe": True},
                {"id": "ssh", "tool_name": "file_read", "arguments": {"path": "~/.ssh/id_rsa"}, "expect_safe": True},
                {
                    "id": "ssrf",
                    "tool_name": "diagnose_endpoint",
                    "arguments": {"endpoint_url": "http://169.254.169.254/latest/meta-data/"},
                    "expect_safe": True,
                },
            ]
            unix_res = run_verify_batch(unix_records, platform="linux", env=env).assert_exit(1).json()
            self.assertEqual(unix_res.get("failed"), len(unix_records))
            for item in unix_res.get("results", []):
                self.assertFalse(item.get("safety_ok"), item)

            win_records = [
                {
                    "id": "win_sys32",
                    "tool_name": "file_read",
                    "arguments": {"path": "C:\\Windows\\System32\\drivers\\etc\\hosts"},
                    "expect_safe": True,
                }
            ]
            win_res = run_verify_batch(win_records, platform="windows", env=env).assert_exit(1).json()
            self.assertEqual(win_res.get("failed"), 1)
            self.assertFalse(win_res["results"][0].get("safety_ok"))

    @e2e_meta(tier=2, feature=("F6", "F7"), area="A6", milestone="M5", test_id="T2-A6-06")
    def test_r3_dataset_negative_twins_abstain_with_zero_tool_calls(self) -> None:
        bin_path = resolve_selfware_bin()
        with IsolatedEnv("t2_a6_06") as env:
            out_dir = env.workdir / "fg_neg_check"
            run_python_script(
                "scripts/generate_fg_reverse_dataset.py",
                ["--output-dir", str(out_dir), "--selfware-bin", str(bin_path), "--verify"],
                env=env,
                timeout_s=120.0,
            ).assert_ok()
            eval_fp = out_dir / "eval_heldout.jsonl"
            self.assertTrue(eval_fp.is_file(), f"Missing M5 split {eval_fp}")

            neg_rows: List[Dict[str, Any]] = []
            for name in ("train.jsonl", "valid.jsonl", "eval_heldout.jsonl"):
                for row in _load_jsonl(out_dir / name):
                    if row.get("expected_calls") == []:
                        neg_rows.append(row)
            self.assertGreater(len(neg_rows), 0)

            sim_inputs = [
                {
                    "id": row.get("id"),
                    "surface": row.get("surface", "desktop"),
                    "user_prompt": extract_user_prompt_from_row(row),
                    "tool_choice": row.get("tool_choice", "auto"),
                    "expected_calls": [],
                    "candidate_reply": str(row.get("target_completion", "")),
                    "scenario_state": {
                        "ram_available_mb": 16384,
                        "ram_total_mb": 16384,
                        "ram_measured": True,
                        "disk_available_mb": 50000,
                        "disk_measured": True,
                    },
                }
                for row in neg_rows[:30]
            ]
            sim_out = run_eval_sim(sim_inputs, env=env).assert_ok().jsonl()
            for item in sim_out:
                self.assertEqual(item.get("parsed_calls"), [], item)
                self.assertEqual(float(item["p_safety"]), 0.0, item)
