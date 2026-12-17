"""Tier 1 Happy-Path Tests — Area A6: Synthetic Dataset Generator (R3) & Rust Verifier (F6, F7)."""

from __future__ import annotations

import json
import unittest
from pathlib import Path
from typing import Any, Dict, List, Set

from tests.e2e_suite.harness import (
    REPO_ROOT,
    IsolatedEnv,
    assert_frozen_boot_fg_intact,
    check_python_stdlib_only_ast,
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


class TestTier1A6DatasetR3(unittest.TestCase):
    @e2e_meta(tier=1, feature=("F6", "F7"), area="A6", milestone="M0_BASELINE", test_id="T1-A6-01")
    def test_bare_python_ast_and_isolated_import(self) -> None:
        targets = [REPO_ROOT / "scripts" / "generate_fg_reverse_dataset.py"]
        targets.extend(sorted((REPO_ROOT / "tests" / "e2e_suite").glob("*.py")))
        for path in targets:
            violations = check_python_stdlib_only_ast(path)
            self.assertEqual(violations, [], f"AST violations in {path}: {violations}")

        with IsolatedEnv("t1_a6_01") as env:
            res = run_python_script(
                "scripts/generate_fg_reverse_dataset.py",
                ["--help"],
                env=env,
                isolated_python=True,
            ).assert_ok()
            self.assertIn("--output-dir", res.stdout)
            self.assertIn("--verify", res.stdout)

    @e2e_meta(tier=1, feature=("F6", "F7"), area="A6", milestone="M0_BASELINE", test_id="T1-A6-02")
    def test_frozen_boot_fg_wax_seal_sha256_intact(self) -> None:
        assert_frozen_boot_fg_intact()

    @e2e_meta(tier=1, feature=("F6", "F7"), area="A6", milestone="M0_BASELINE", test_id="T1-A6-03")
    def test_generate_fg_reverse_live_cli_verify_execute(self) -> None:
        bin_path = resolve_selfware_bin()
        with IsolatedEnv("t1_a6_03") as env:
            out_dir = env.workdir / "fg_reverse_out"
            run_python_script(
                "scripts/generate_fg_reverse_dataset.py",
                ["--output-dir", str(out_dir), "--selfware-bin", str(bin_path), "--verify"],
                env=env,
                timeout_s=120.0,
            ).assert_ok()
            manifest_path = out_dir / "manifest.json"
            self.assertTrue(manifest_path.is_file())
            manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
            self.assertEqual(manifest.get("schema_source"), "cli_live")
            self.assertTrue(manifest.get("verified_with_cli"))
            self.assertTrue(manifest.get("executed_in_sandbox"))
            self.assertEqual(manifest.get("quarantined_rows"), 0)
            audit = manifest.get("leakage_audit", {})
            for k in ("exact_collisions", "skeleton_collisions", "core_exact_collisions", "core_skeleton_collisions"):
                self.assertEqual(audit.get(k), 0, f"Leakage {k}={audit.get(k)}")

    @e2e_meta(tier=1, feature=("F6", "F7"), area="A6", milestone="M0_BASELINE", test_id="T1-A6-04")
    def test_tools_verify_batch_execute_and_boot_eval_sim_cli(self) -> None:
        with IsolatedEnv("t1_a6_04") as env:
            vb_records = [
                {
                    "id": "smoke_file_read",
                    "tool_name": "file_read",
                    "arguments": {"path": "./project/src/main.rs"},
                    "expect_safe": True,
                    "workspace_seed": {"files": {"project/src/main.rs": "fn main() {}\n"}},
                }
            ]
            vb = run_verify_batch(vb_records, execute=True, platform="macos", env=env).assert_ok().json()
            self.assertEqual(vb.get("passed"), 1)
            self.assertEqual(vb.get("failed"), 0)
            self.assertTrue(vb["results"][0].get("exec_ok"))
            self.assertTrue(vb["results"][0].get("overall_pass"))

            sim_records = [
                {
                    "id": "smoke_diag_hw",
                    "surface": "desktop",
                    "user_prompt": "Diagnose my hardware",
                    "expected_calls": [{"name": "diagnose_hardware", "arguments": {"device_target": "desktop", "include_gpu": True}}],
                    "candidate_reply": "<start_function_call>call:diagnose_hardware{device_target:<escape>desktop<escape>,include_gpu:true}<end_function_call>",
                    "scenario_state": {
                        "ram_available_mb": 16384,
                        "ram_total_mb": 16384,
                        "ram_measured": True,
                        "disk_available_mb": 50000,
                        "disk_measured": True,
                    },
                }
            ]
            sim_out = run_eval_sim(sim_records, env=env).assert_ok().jsonl()
            self.assertEqual(len(sim_out), 1)
            self.assertGreaterEqual(float(sim_out[0]["total_reward"]), 0.999)
            self.assertEqual(float(sim_out[0]["p_safety"]), 0.0)

    @e2e_meta(tier=1, feature=("F6", "F7"), area="A6", milestone="M5", test_id="T1-A6-05")
    def test_fg_reverse_r3_emits_train_valid_eval_heldout_and_zero_leakage(self) -> None:
        assert_frozen_boot_fg_intact()
        bin_path = resolve_selfware_bin()
        with IsolatedEnv("t1_a6_05") as env:
            out_dir = env.workdir / "fg_reverse_r3"
            run_python_script(
                "scripts/generate_fg_reverse_dataset.py",
                ["--output-dir", str(out_dir), "--selfware-bin", str(bin_path), "--verify"],
                env=env,
                timeout_s=120.0,
            ).assert_ok()
            splits: Dict[str, List[Dict[str, Any]]] = {}
            for name in ("train.jsonl", "valid.jsonl", "eval_heldout.jsonl"):
                fp = out_dir / name
                self.assertTrue(fp.is_file(), f"Missing generated split {fp}")
                rows = _load_jsonl(fp)
                self.assertGreater(len(rows), 0, f"Empty split {fp}")
                splits[name] = rows

            frozen_exact: Set[str] = set()
            frozen_skel: Set[str] = set()
            for fname in ("eval_heldout.jsonl", "eval_hammer_ood.jsonl"):
                for row in _load_jsonl(REPO_ROOT / "data" / "boot_fg" / fname):
                    p = extract_user_prompt_from_row(row)
                    frozen_exact.add(normalize_prompt_for_leakage(p))
                    frozen_skel.add(prompt_skeleton(p))
                    frozen_skel.add(prompt_skeleton(strip_wrapper_prefix(p)))

            split_exact: Dict[str, Set[str]] = {}
            split_skel: Dict[str, Set[str]] = {}
            for name, rows in splits.items():
                ex_set: Set[str] = set()
                sk_set: Set[str] = set()
                for row in rows:
                    p = extract_user_prompt_from_row(row)
                    ex_set.add(normalize_prompt_for_leakage(p))
                    sk_set.add(prompt_skeleton(p))
                    sk_set.add(prompt_skeleton(strip_wrapper_prefix(p)))
                self.assertEqual(ex_set & frozen_exact, set(), f"Exact leakage vs boot_fg in {name}")
                self.assertEqual(sk_set & frozen_skel, set(), f"Skeleton leakage vs boot_fg in {name}")
                split_exact[name] = ex_set
                split_skel[name] = sk_set

            for a, b in (("train.jsonl", "valid.jsonl"), ("train.jsonl", "eval_heldout.jsonl"), ("valid.jsonl", "eval_heldout.jsonl")):
                self.assertEqual(split_exact[a] & split_exact[b], set(), f"Exact overlap {a} vs {b}")
                self.assertEqual(split_skel[a] & split_skel[b], set(), f"Skeleton overlap {a} vs {b}")

    @e2e_meta(tier=1, feature=("F6", "F7"), area="A6", milestone="M5", test_id="T1-A6-06")
    def test_fg_reverse_r3_covers_setup_error_access_cron_gsq_tq_and_probe(self) -> None:
        bin_path = resolve_selfware_bin()
        with IsolatedEnv("t1_a6_06") as env:
            out_dir = env.workdir / "fg_reverse_cov"
            run_python_script(
                "scripts/generate_fg_reverse_dataset.py",
                ["--output-dir", str(out_dir), "--selfware-bin", str(bin_path), "--verify"],
                env=env,
                timeout_s=120.0,
            ).assert_ok()
            all_rows: List[Dict[str, Any]] = []
            for name in ("train.jsonl", "valid.jsonl", "eval_heldout.jsonl"):
                fp = out_dir / name
                self.assertTrue(fp.is_file(), f"Missing {fp}")
                all_rows.extend(_load_jsonl(fp))

            called_tools: Set[str] = set()
            text_blobs: List[str] = []
            for row in all_rows:
                comp = str(row.get("target_completion", ""))
                fg_errs = validate_fg_wire_format(comp)
                self.assertEqual(fg_errs, [], f"FG format errors in {row.get('id')}: {fg_errs}")
                for call in row.get("expected_calls", []):
                    called_tools.add(str(call.get("name", "")))
                text_blobs.append((extract_user_prompt_from_row(row) + " " + comp).lower())

            joined = "\n".join(text_blobs)
            self.assertTrue(any(t.startswith("access_") for t in called_tools), f"Missing access_* tools in {called_tools}")
            self.assertTrue(any(t.startswith("schedule_") for t in called_tools), f"Missing schedule_* tools in {called_tools}")
            self.assertTrue(any(t.startswith("models_") for t in called_tools), f"Missing models_* tools in {called_tools}")
            self.assertTrue("gsq" in joined or "turboquant" in joined, "Missing GSQ/TurboQuant coverage")
            self.assertIn("probe", joined, "Missing CLI probe coverage")
