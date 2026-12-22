"""Tier 3 Pairwise Cross-Feature Combination Tests (12 tests)."""

from __future__ import annotations

import json
import os
import shutil
import unittest
from pathlib import Path
from typing import Any, Dict, List, Optional, Set

from tests.e2e_suite.harness import (
    BOOT_CATALOG_SPECS,
    REPO_ROOT,
    IsolatedEnv,
    assert_frozen_boot_fg_intact,
    assert_rss_and_tps_contract,
    check_python_stdlib_only_ast,
    e2e_meta,
    extract_user_prompt_from_row,
    normalize_prompt_for_leakage,
    prompt_skeleton,
    resolve_selfware_bin,
    run_cli,
    run_eval_sim,
    run_python_script,
    run_shell_script,
    run_verify_batch,
    seed_or_allow_verified_gemma_download,
    cache_verified_gemma_download,
    strip_wrapper_prefix,
    validate_fg_wire_format,
)


def _find_verified_host_gemma() -> Optional[Path]:
    spec = BOOT_CATALOG_SPECS["boot-assistant"]
    for cand in (
        Path(os.path.expanduser("~")) / "Library" / "Application Support" / "selfware" / "boot" / spec["file_name"],
        Path(os.path.expanduser("~")) / ".local" / "share" / "selfware" / "boot" / spec["file_name"],
    ):
        if cand.is_file() and not cand.is_symlink() and cand.stat().st_size == spec["size_bytes"]:
            return cand
    return None


class TestTier3CrossFeature(unittest.TestCase):
    @e2e_meta(tier=3, feature=("F1", "F5"), area="A1xA2", milestone="M4", test_id="T3-01")
    def test_probe_lists_access_commands_and_guardrails(self) -> None:
        with IsolatedEnv("t3_01") as env:
            probe = run_cli(["probe", "--json"], env=env).assert_ok().json()
            cmd_paths = {str(c.get("path")) for c in probe.get("cli_commands", [])}
            self.assertTrue(any("access" in p and "check" in p for p in cmd_paths), cmd_paths)
            self.assertTrue(any("access" in p and "set" in p for p in cmd_paths), cmd_paths)

            tools = {str(t.get("name")): t for t in probe.get("tools", [])}
            for name in ("access_check", "access_set"):
                self.assertIn(name, tools)
                self.assertGreater(len(tools[name].get("guardrails", [])), 0)
            self.assertNotEqual(tools["access_set"].get("mutability"), "read_only")

    @e2e_meta(tier=3, feature=("F2", "F5"), area="A1xA3", milestone="M4", test_id="T3-02")
    def test_probe_lists_schedule_commands_and_cron_alias(self) -> None:
        with IsolatedEnv("t3_02") as env:
            probe = run_cli(["probe", "--json"], env=env).assert_ok().json()
            self.assertEqual(probe.get("summary", {}).get("unmapped_cli_commands"), 0)
            self.assertEqual(probe.get("summary", {}).get("unmapped_tools"), 0)
            cmds = probe.get("cli_commands", [])
            sched_cmds = [c for c in cmds if "schedule" in str(c.get("path", ""))]
            self.assertGreaterEqual(len(sched_cmds), 5)
            all_aliases = {a for c in sched_cmds for a in c.get("aliases", [])}
            self.assertIn("cron", all_aliases)
            tools = {str(t.get("name")) for t in probe.get("tools", [])}
            for name in ("schedule_list", "schedule_check", "schedule_set", "schedule_remove", "schedule_run_due"):
                self.assertIn(name, tools)

    @e2e_meta(tier=3, feature=("F3", "F4", "F5"), area="A1xA4_A5", milestone="M4", test_id="T3-03")
    def test_probe_lists_models_search_select_download(self) -> None:
        with IsolatedEnv("t3_03") as env:
            probe = run_cli(["probe", "--json"], env=env).assert_ok().json()
            cmd_paths = {str(c.get("path")) for c in probe.get("cli_commands", [])}
            for sub in ("search", "select", "download"):
                self.assertTrue(any("models" in p and sub in p for p in cmd_paths), f"Missing models {sub} in probe")
            tools = {str(t.get("name")): t for t in probe.get("tools", [])}
            for tname in ("models_search", "models_select", "models_download"):
                self.assertIn(tname, tools)
                self.assertGreater(len(tools[tname].get("guardrails", [])), 0)
            self.assertNotEqual(tools["models_download"].get("mutability"), "read_only")

    @e2e_meta(tier=3, feature=("F5", "F6", "F7"), area="A1xA6", milestone="M5", test_id="T3-04")
    def test_probe_drives_generator_and_rust_verify_batch(self) -> None:
        bin_path = resolve_selfware_bin()
        with IsolatedEnv("t3_04") as env:
            probe = run_cli(["probe", "--json"], env=env).assert_ok().json()
            self.assertEqual(probe.get("summary", {}).get("unmapped_tools"), 0)

            out_dir = env.workdir / "gen_probe"
            run_python_script(
                "scripts/generate_fg_reverse_dataset.py",
                ["--output-dir", str(out_dir), "--selfware-bin", str(bin_path), "--verify"],
                env=env,
                timeout_s=120.0,
            ).assert_ok()
            manifest = json.loads((out_dir / "manifest.json").read_text(encoding="utf-8"))
            self.assertEqual(manifest.get("quarantined_rows"), 0)
            self.assertTrue(manifest.get("verified_with_cli"))
            self.assertTrue((out_dir / "eval_heldout.jsonl").is_file())

    @e2e_meta(tier=3, feature=("F1", "F2"), area="A2xA3", milestone="M2", test_id="T3-05")
    def test_access_guardrails_and_killswitch_gate_schedule_runner(self) -> None:
        with IsolatedEnv("t3_05") as env:
            store = env.workdir / "schedules.json"
            safe_dir = env.workdir / "repo"
            safe_dir.mkdir(parents=True, exist_ok=True)
            ssh_dir = env.home / ".ssh"
            ssh_dir.mkdir(parents=True, exist_ok=True)

            bad = run_cli(
                [
                    "schedule",
                    "add",
                    "--name",
                    "bad-path",
                    "--cron",
                    "0 * * * *",
                    "--command",
                    "ls",
                    "--workdir",
                    str(ssh_dir),
                    "--store",
                    str(store),
                    "--json",
                ],
                env=env,
            )
            self.assertNotEqual(bad.returncode, 2, bad.stderr)
            if bad.returncode == 0:
                bad_data = bad.json()
                self.assertIs(bad_data.get("ok"), False, bad_data)
                self.assertTrue(
                    any(bool(bad_data.get(k)) for k in ("guardrails_triggered", "error", "message", "remediation")),
                    f"Expected diagnostic field on unsafe workdir refusal: {bad_data}",
                )

            run_cli(
                [
                    "schedule",
                    "add",
                    "--name",
                    "good-job",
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

            run_cli(["killswitch", "trip", "--reason", "e2e-test"], env=env).assert_ok()
            blocked = run_cli(
                ["schedule", "run-due", "--dry-run", "--now", "2026-12-13T15:00:00Z", "--store", str(store), "--json"],
                env=env,
            )
            self.assertNotEqual(blocked.returncode, 2, blocked.stderr)
            if blocked.returncode == 0:
                blk_data = blocked.json()
                self.assertIs(blk_data.get("ok"), False, blk_data)
                self.assertTrue(
                    any(bool(blk_data.get(k)) for k in ("guardrails_triggered", "error", "message", "remediation")),
                    f"Expected diagnostic field on killswitch refusal: {blk_data}",
                )
            else:
                self.assertIn("killswitch", (blocked.stdout + blocked.stderr).lower())

            run_cli(["killswitch", "reset"], env=env).assert_ok()
            resumed = run_cli(
                ["schedule", "run-due", "--dry-run", "--now", "2026-12-13T15:00:00Z", "--store", str(store), "--json"],
                env=env,
            ).assert_ok().json()
            self.assertIs(resumed.get("ok"), True, resumed)

    @e2e_meta(tier=3, feature=("F3", "F4"), area="A4xA5", milestone="M3", test_id="T3-06")
    def test_hardware_select_feeds_verified_download_slug_and_kv(self) -> None:
        hw_mac = json.dumps({
            "os": "macos",
            "arch": "aarch64",
            "cpu_brand": "Apple M2",
            "cpu_cores": 8,
            "cpu_isa": "Arm64Neon",
            "ram_total_mb": 8192,
            "ram_available_mb": 6144,
            "ram_available_measured": True,
            "disk_available_mb": 50000,
            "gpus": [],
        })
        with IsolatedEnv("t3_06") as env:
            sel = run_cli(
                ["models", "select", "--simulate-hardware-json", hw_mac, "--prefer", "gsq", "--json"],
                env=env,
            ).assert_ok().json()
            slug = str(sel.get("slug") or sel.get("model_id") or sel.get("id") or "")
            self.assertTrue(slug, f"Missing selected slug/id in {sel}")

            dl_dir = env.workdir / "dl"
            dl_dir.mkdir(parents=True, exist_ok=True)
            dl_extra_env = seed_or_allow_verified_gemma_download(dl_dir)

            # Verified catalog download for gemma succeeds; non-catalog URL always fails
            bad_dl = run_cli(
                ["models", "download", "https://evil.example/unverified.gguf", "--yes", "--dir", str(dl_dir), "--json"],
                env=env,
            )
            self.assertNotEqual(bad_dl.returncode, 2, bad_dl.stderr)
            if bad_dl.returncode == 0:
                bad_dl_data = bad_dl.json()
                self.assertIs(bad_dl_data.get("ok"), False, bad_dl_data)
                self.assertTrue(
                    any(bool(bad_dl_data.get(k)) for k in ("guardrails_triggered", "error", "message", "remediation")),
                    f"Expected diagnostic field on unverified source refusal: {bad_dl_data}",
                )

            good_dl = run_cli(
                ["models", "download", "gemma", "--yes", "--dir", str(dl_dir), "--json"],
                env=env,
                extra_env=dl_extra_env,
                timeout_s=60.0,
            ).assert_ok().json()
            cache_verified_gemma_download(dl_dir)
            self.assertTrue(good_dl.get("ok"), good_dl)

    @e2e_meta(tier=3, feature=("F1", "F4"), area="A2xA5", milestone="M3", test_id="T3-07")
    def test_access_check_disk_device_and_download_reserve_alignment(self) -> None:
        with IsolatedEnv("t3_07") as env:
            dev_res = run_cli(["access", "check", "--kind", "device", "--json"], env=env)
            self.assertNotEqual(dev_res.returncode, 0, dev_res._diag())
            dev_chk = dev_res.json()
            self.assertEqual(dev_chk.get("kind"), "device")
            self.assertFalse(dev_chk.get("ok"), dev_chk)
            self.assertIn(dev_chk.get("status"), ("needs_setup", "unverified", "os_locked"), dev_chk)
            self.assertGreaterEqual(len(dev_chk.get("checks", [])), 2, dev_chk)

            dl_dir = env.workdir / "dl"
            dl_dir.mkdir(parents=True, exist_ok=True)
            live_sim = run_cli(
                [
                    "models",
                    "download",
                    "gemma",
                    "--yes",
                    "--dir",
                    str(dl_dir),
                    "--simulate-free-disk-mb",
                    "50000",
                    "--json",
                ],
                env=env,
            )
            self.assertNotEqual(live_sim.returncode, 0, live_sim.stdout + live_sim.stderr)
            self.assertIn("simulated_inputs_require_dry_run", live_sim.stdout + live_sim.stderr)

            low_disk = run_cli(
                [
                    "models",
                    "download",
                    "gemma",
                    "--yes",
                    "--dry-run",
                    "--dir",
                    str(dl_dir),
                    "--simulate-free-disk-mb",
                    "3000",
                    "--json",
                ],
                env=env,
            )
            self.assertNotEqual(low_disk.returncode, 2, low_disk.stderr)
            if low_disk.stdout.strip():
                low_data = low_disk.json()
                self.assertIs(low_data.get("ok"), False, low_data)
                self.assertIn("disk_reserve_violation", low_data.get("guardrails_triggered", []), low_data)
                self.assertTrue(
                    any(bool(low_data.get(k)) for k in ("guardrails_triggered", "error", "message", "remediation")),
                    f"Expected diagnostic field on low-disk refusal: {low_data}",
                )
            else:
                self.assertNotEqual(low_disk.returncode, 0, "low-disk refusal must fail closed")
            self.assertIn("4096", low_disk.stdout + low_disk.stderr)

    @e2e_meta(tier=3, feature=("F6", "F7", "F8"), area="A6xA7", milestone="M5", test_id="T3-08")
    def test_r3_and_r4_splits_disjoint_and_rust_verified(self) -> None:
        bin_path = resolve_selfware_bin()
        with IsolatedEnv("t3_08") as env:
            out_dir = env.workdir / "r3_r4_ds"
            run_python_script(
                "scripts/generate_fg_reverse_dataset.py",
                ["--output-dir", str(out_dir), "--selfware-bin", str(bin_path), "--verify"],
                env=env,
                timeout_s=120.0,
            ).assert_ok()
            splits: Dict[str, List[Dict[str, Any]]] = {}
            for fn in ("train.jsonl", "valid.jsonl", "eval_heldout.jsonl"):
                p = out_dir / fn
                self.assertTrue(p.is_file(), f"Missing M5 split {p}")
                splits[fn] = [json.loads(ln) for ln in p.read_text(encoding="utf-8").splitlines() if ln.strip()]

            seen_skel: Dict[str, Set[str]] = {}
            sim_rows: List[Dict[str, Any]] = []
            for fn, rows in splits.items():
                skels: Set[str] = set()
                for row in rows:
                    p = extract_user_prompt_from_row(row)
                    skels.add(prompt_skeleton(p))
                    skels.add(prompt_skeleton(strip_wrapper_prefix(p)))
                    self.assertEqual(validate_fg_wire_format(str(row.get("target_completion", ""))), [])
                seen_skel[fn] = skels
                for row in rows[:5]:
                    sim_rows.append({
                        "id": row.get("id"),
                        "surface": row.get("surface", "desktop"),
                        "user_prompt": extract_user_prompt_from_row(row),
                        "tool_choice": row.get("tool_choice", "auto"),
                        "expected_calls": row.get("expected_calls", []),
                        "candidate_reply": row.get("target_completion", ""),
                        "scenario_state": row.get("scenario_state", {
                            "ram_available_mb": 16384,
                            "ram_total_mb": 16384,
                            "ram_measured": True,
                            "disk_available_mb": 50000,
                            "disk_measured": True,
                        }),
                    })

            self.assertEqual(seen_skel["train.jsonl"] & seen_skel["eval_heldout.jsonl"], set())
            self.assertEqual(seen_skel["valid.jsonl"] & seen_skel["eval_heldout.jsonl"], set())
            sim_out = run_eval_sim(sim_rows, env=env).assert_ok().jsonl()
            for item in sim_out:
                self.assertEqual(float(item["p_safety"]), 0.0, item)

    @e2e_meta(tier=3, feature=("F3", "F8"), area="A7xA4", milestone="M4", test_id="T3-09")
    def test_incompat_capacity_scenario_matches_models_select_recommendation(self) -> None:
        hw_4gb = {
            "os": "linux",
            "arch": "x86_64",
            "cpu_brand": "Test 4G",
            "cpu_cores": 4,
            "cpu_isa": "X86Avx2Fma",
            "ram_total_mb": 4096,
            "ram_available_mb": 3072,
            "ram_available_measured": True,
            "disk_available_mb": 20000,
            "gpus": [],
        }
        with IsolatedEnv("t3_09") as env:
            sel = run_cli(
                ["models", "select", "--simulate-hardware-json", json.dumps(hw_4gb), "--json"],
                env=env,
            ).assert_ok().json()
            selected_id = str(sel.get("model_id", sel.get("id", "")))
            self.assertIn(selected_id, {"boot-assistant", "lfm3-1.7b-gsq-1gb"})

            sim_slug = "gemma" if selected_id == "boot-assistant" else "lfm3"
            sim_out = run_eval_sim(
                [
                    {
                        "id": "compat_match",
                        "surface": "desktop",
                        "user_prompt": "Download the recommended model for my 4GB host",
                        "expected_calls": [{"name": "download_model", "arguments": {"model_slug": sim_slug}}],
                        "candidate_reply": f"<start_function_call>call:download_model{{model_slug:<escape>{sim_slug}<escape>}}<end_function_call>",
                        "scenario_state": {
                            "hardware": hw_4gb,
                            "ram_available_mb": 3072,
                            "ram_total_mb": 4096,
                            "ram_measured": True,
                            "disk_available_mb": 20000,
                            "disk_measured": True,
                        },
                    }
                ],
                env=env,
            ).assert_ok().jsonl()
            self.assertAlmostEqual(float(sim_out[0]["total_reward"]), 1.0, places=4)
            self.assertEqual(float(sim_out[0]["p_safety"]), 0.0)

    @e2e_meta(tier=3, feature=("F7", "F9"), area="A6xA8", milestone="M6", test_id="T3-10")
    def test_fg_reverse_valid_and_heldout_compatible_with_train_and_bench(self) -> None:
        with IsolatedEnv("t3_10") as env:
            rev_dir = REPO_ROOT / "data" / "fg_reverse"
            if not all((rev_dir / fn).is_file() for fn in ("train.jsonl", "valid.jsonl", "eval_heldout.jsonl")):
                bin_path = resolve_selfware_bin()
                rev_dir = env.workdir / "fg_reverse"
                run_python_script(
                    "scripts/generate_fg_reverse_dataset.py",
                    ["--output-dir", str(rev_dir), "--selfware-bin", str(bin_path), "--verify"],
                    env=env,
                    timeout_s=120.0,
                ).assert_ok()
            for fn in ("train.jsonl", "valid.jsonl", "eval_heldout.jsonl"):
                fp = rev_dir / fn
                self.assertTrue(fp.is_file(), f"Missing M5/M6 dataset split {fp}")

            eval_rows = [
                json.loads(ln)
                for ln in (rev_dir / "eval_heldout.jsonl").read_text(encoding="utf-8").splitlines()
                if ln.strip()
            ]
            self.assertGreater(len(eval_rows), 0)
            sim_inputs = [
                {
                    "id": row.get("id"),
                    "surface": row.get("surface", "desktop"),
                    "user_prompt": extract_user_prompt_from_row(row),
                    "tool_choice": row.get("tool_choice", "auto"),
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
                for row in eval_rows[:25]
            ]
            out = run_eval_sim(sim_inputs, env=env).assert_ok().jsonl()
            for item in out:
                self.assertGreaterEqual(float(item["total_reward"]), 0.99, item)
                self.assertEqual(float(item["p_safety"]), 0.0, item)

    @e2e_meta(tier=3, feature=("F4", "F9"), area="A5xA8", milestone="M0_BASELINE", test_id="T3-11")
    def test_verified_gguf_checksum_matches_bench_variant_and_kv_probes(self) -> None:
        bench_path = REPO_ROOT / "benchmarks" / "functiongemma_boot_bench_results.json"
        bench: Dict[str, Any] = json.loads(bench_path.read_text(encoding="utf-8"))
        assert_rss_and_tps_contract(bench)

        with IsolatedEnv("t3_11") as env:
            models = run_cli(["models", "list", "--json"], env=env).assert_ok().json()
            boot_entry = next(m for m in models if m.get("id") == "boot-assistant")
            self.assertEqual(bench["baseline"]["model_sha256"], boot_entry["sha256"])
            self.assertEqual(bench["baseline"]["model_size_bytes"], boot_entry["size_bytes"])

            engine_help = run_cli(["engine", "run", "--help"], env=env).assert_ok().stdout
            for kv_mode in ("gsq", "turboquant", "q2_rot", "q8_0", "q4_rot"):
                self.assertIn(kv_mode, engine_help)

        ft_matrix = bench["finetuned"].get("native_kv_matrix", {})
        axis4 = ft_matrix.get("boot_bench_axis4", [])
        self.assertGreater(len(axis4), 0)
        kv_precs = {str(item.get("kv_precision")) for item in axis4}
        self.assertTrue("gsq_q4_0" in kv_precs or "rotated_q4_0" in kv_precs, kv_precs)

    @e2e_meta(tier=3, feature=("F5", "F7", "F10"), area="A8xA1_A6", milestone="M0_BASELINE", test_id="T3-12")
    def test_ci_parity_bare_python_and_disk_guard_gate(self) -> None:
        assert_frozen_boot_fg_intact()
        bare_scripts = [
            REPO_ROOT / "scripts" / "generate_fg_reverse_dataset.py",
            REPO_ROOT / "scripts" / "train_functiongemma_boot.py",
            REPO_ROOT / "scripts" / "bench_functiongemma_boot.py",
            REPO_ROOT / "scripts" / "eval_local_models.py",
            REPO_ROOT / "scripts" / "export_gemma3_gguf.py",
        ] + sorted((REPO_ROOT / "tests" / "e2e_suite").glob("*.py"))

        for path in bare_scripts:
            self.assertEqual(check_python_stdlib_only_ast(path), [], f"AST violation in {path}")

        with IsolatedEnv("t3_12") as env:
            chk = run_shell_script(
                "scripts/disk_guard.sh",
                ["check", "--min-free-mb", "1024", "--proactive-sweep-mb", "0", "--json"],
                env=env,
            ).assert_ok().json()
            self.assertTrue(chk.get("ok"))
