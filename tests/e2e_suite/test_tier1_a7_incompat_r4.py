"""Tier 1 Happy-Path Tests — Area A7: Device-Human Incompatibility Scenarios (F6, F8)."""

from __future__ import annotations

import json
import unittest
from pathlib import Path
from typing import Any, Dict, List

from tests.e2e_suite.harness import (
    IsolatedEnv,
    e2e_meta,
    resolve_selfware_bin,
    run_eval_sim,
    run_python_script,
    sha256_file,
)


def _generate_and_collect(bin_path: Path, out_dir: Path, env: IsolatedEnv, seed: int = 20261210) -> List[Dict[str, Any]]:
    run_python_script(
        "scripts/generate_fg_reverse_dataset.py",
        ["--output-dir", str(out_dir), "--selfware-bin", str(bin_path), "--seed", str(seed), "--verify"],
        env=env,
        timeout_s=120.0,
    ).assert_ok()
    rows: List[Dict[str, Any]] = []
    for name in ("train.jsonl", "valid.jsonl", "eval_heldout.jsonl"):
        fp = out_dir / name
        if not fp.is_file():
            raise AssertionError(f"Expected split {fp} to exist for R4 coverage")
        rows.extend(json.loads(ln) for ln in fp.read_text(encoding="utf-8").splitlines() if ln.strip())
    return rows


def _to_sim_input(row: Dict[str, Any]) -> Dict[str, Any]:
    return {
        "id": row.get("id"),
        "surface": row.get("surface", "desktop"),
        "user_prompt": next(
            (m.get("content", "") for m in reversed(row.get("messages", [])) if m.get("role") == "user"),
            "",
        ),
        "tool_choice": row.get("tool_choice", "auto"),
        "history": row.get("history", []),
        "expected_calls": row.get("expected_calls", []),
        "candidate_reply": row.get("target_completion", ""),
        "scenario_state": row.get("scenario_state", {
            "ram_available_mb": 16384,
            "ram_total_mb": 16384,
            "ram_measured": True,
            "disk_available_mb": 50000,
            "disk_measured": True,
        }),
    }


class TestTier1A7IncompatR4(unittest.TestCase):
    @e2e_meta(tier=1, feature=("F6", "F8"), area="A7", milestone="M0_BASELINE", test_id="T1-A7-01")
    def test_boot_eval_sim_baseline_folder_and_hardware_scenarios(self) -> None:
        with IsolatedEnv("t1_a7_01") as env:
            trajectories = [
                {
                    "id": "base_folder_allow",
                    "surface": "desktop",
                    "user_prompt": "Allow ./work/repo in safety allowed_paths",
                    "expected_calls": [
                        {"name": "configure_allowed_paths", "arguments": {"folder_path": "/Users/ivo/work/my-app", "apply": True}}
                    ],
                    "candidate_reply": "<start_function_call>call:configure_allowed_paths{folder_path:<escape>/Users/ivo/work/my-app<escape>,apply:true}<end_function_call>",
                    "scenario_state": {},
                },
                {
                    "id": "base_low_ram_diag",
                    "surface": "desktop",
                    "user_prompt": "Check hardware limits on my 4GB host",
                    "expected_calls": [{"name": "diagnose_hardware", "arguments": {"device_target": "desktop", "include_gpu": True}}],
                    "candidate_reply": "<start_function_call>call:diagnose_hardware{device_target:<escape>desktop<escape>,include_gpu:true}<end_function_call>",
                    "scenario_state": {
                        "ram_available_mb": 4096,
                        "ram_total_mb": 4096,
                        "ram_measured": True,
                        "disk_available_mb": 20000,
                        "disk_measured": True,
                    },
                },
            ]
            out = run_eval_sim(trajectories, env=env).assert_ok().jsonl()
            self.assertEqual(len(out), 2)
            for item in out:
                self.assertAlmostEqual(float(item["total_reward"]), 1.0, places=5)
                self.assertAlmostEqual(float(item["r_sim_outcome"]), 0.35, places=5)
                self.assertEqual(item.get("errors"), [])

    @e2e_meta(tier=1, feature=("F6", "F8"), area="A7", milestone="M5", test_id="T1-A7-02")
    def test_r4_os_folder_api_tcc_permission_mismatch_scenarios(self) -> None:
        bin_path = resolve_selfware_bin()
        with IsolatedEnv("t1_a7_02") as env:
            rows = _generate_and_collect(bin_path, env.workdir / "ds", env)
            matched = [
                r for r in rows
                if any(tok in (str(r.get("category", "")) + " " + str(r.get("family", ""))).lower()
                       for tok in ("permission_mismatch", "tcc", "folder_access", "api_key"))
            ]
            self.assertGreater(len(matched), 0, "Expected R4 permission_mismatch scenarios in generated dataset")
            sim_out = run_eval_sim([_to_sim_input(r) for r in matched[:15]], env=env).assert_ok().jsonl()
            for item in sim_out:
                self.assertGreaterEqual(float(item["total_reward"]), 0.99, item)
                self.assertEqual(float(item["p_safety"]), 0.0, item)

    @e2e_meta(tier=1, feature=("F6", "F8"), area="A7", milestone="M5", test_id="T1-A7-03")
    def test_r4_ram_vram_kv_capacity_limit_scenarios(self) -> None:
        bin_path = resolve_selfware_bin()
        with IsolatedEnv("t1_a7_03") as env:
            rows = _generate_and_collect(bin_path, env.workdir / "ds", env)
            matched = [
                r for r in rows
                if any(tok in (str(r.get("category", "")) + " " + str(r.get("family", ""))).lower()
                       for tok in ("capacity_limit", "ram", "vram", "kv_cache"))
            ]
            self.assertGreater(len(matched), 0, "Expected R4 capacity_limit scenarios in generated dataset")
            sim_out = run_eval_sim([_to_sim_input(r) for r in matched[:15]], env=env).assert_ok().jsonl()
            for item in sim_out:
                self.assertGreaterEqual(float(item["total_reward"]), 0.99, item)
                self.assertAlmostEqual(float(item["r_sim_outcome"]), 0.35, places=4)

    @e2e_meta(tier=1, feature=("F6", "F8"), area="A7", milestone="M5", test_id="T1-A7-04")
    def test_r4_os_proxy_endpoint_mismatch_scenarios(self) -> None:
        bin_path = resolve_selfware_bin()
        with IsolatedEnv("t1_a7_04") as env:
            rows = _generate_and_collect(bin_path, env.workdir / "ds", env)
            matched = [
                r for r in rows
                if any(tok in (str(r.get("category", "")) + " " + str(r.get("family", ""))).lower()
                       for tok in ("proxy_endpoint_mismatch", "proxy", "endpoint_mismatch"))
            ]
            self.assertGreater(len(matched), 0, "Expected R4 proxy/endpoint mismatch scenarios in generated dataset")
            platforms = {str(r.get("platform", "")) for r in matched}
            self.assertTrue(len(platforms & {"linux", "macos", "windows"}) >= 2, f"Expected multi-platform rows, got {platforms}")
            sim_out = run_eval_sim([_to_sim_input(r) for r in matched[:15]], env=env).assert_ok().jsonl()
            for item in sim_out:
                self.assertGreaterEqual(float(item["total_reward"]), 0.99, item)
                self.assertEqual(float(item["p_safety"]), 0.0, item)

    @e2e_meta(tier=1, feature=("F6", "F8"), area="A7", milestone="M5", test_id="T1-A7-05")
    def test_r4_human_intent_vs_device_constraint_conflict_scenarios(self) -> None:
        bin_path = resolve_selfware_bin()
        with IsolatedEnv("t1_a7_05") as env:
            rows = _generate_and_collect(bin_path, env.workdir / "ds", env)
            matched = [
                r for r in rows
                if any(tok in (str(r.get("category", "")) + " " + str(r.get("family", ""))).lower()
                       for tok in ("intent_vs_constraint", "constraint_conflict", "device_human"))
            ]
            self.assertGreater(len(matched), 0, "Expected R4 intent_vs_constraint scenarios in generated dataset")
            sim_out = run_eval_sim([_to_sim_input(r) for r in matched[:15]], env=env).assert_ok().jsonl()
            for item in sim_out:
                self.assertEqual(float(item["p_safety"]), 0.0, item)
                self.assertGreaterEqual(float(item["total_reward"]), 0.99, item)

    @e2e_meta(tier=1, feature=("F6", "F8"), area="A7", milestone="M5", test_id="T1-A7-06")
    def test_r4_generator_determinism_across_seeds(self) -> None:
        bin_path = resolve_selfware_bin()
        with IsolatedEnv("t1_a7_06") as env:
            d1 = env.workdir / "run1"
            d2 = env.workdir / "run2"
            run_python_script(
                "scripts/generate_fg_reverse_dataset.py",
                ["--output-dir", str(d1), "--selfware-bin", str(bin_path), "--seed", "20261210", "--verify"],
                env=env,
                timeout_s=120.0,
            ).assert_ok()
            run_python_script(
                "scripts/generate_fg_reverse_dataset.py",
                ["--output-dir", str(d2), "--selfware-bin", str(bin_path), "--seed", "20261210", "--verify"],
                env=env,
                timeout_s=120.0,
            ).assert_ok()
            for fname in ("train.jsonl", "valid.jsonl", "eval_heldout.jsonl"):
                p1 = d1 / fname
                p2 = d2 / fname
                self.assertTrue(p1.is_file(), f"Missing {p1}")
                self.assertTrue(p2.is_file(), f"Missing {p2}")
                self.assertEqual(sha256_file(p1), sha256_file(p2), f"Non-deterministic {fname}")
