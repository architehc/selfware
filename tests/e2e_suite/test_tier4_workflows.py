"""Tier 4 End-to-End Realistic User Workflow Tests (8 workflows)."""

from __future__ import annotations

import json
import os
import re
import shutil
import unittest
from pathlib import Path
from typing import Any, Dict, List, Optional

from tests.e2e_suite.harness import (
    BOOT_CATALOG_SPECS,
    CANONICAL_27_UI_WIDGETS,
    REPO_ROOT,
    IsolatedEnv,
    assert_frozen_boot_fg_intact,
    assert_rss_and_tps_contract,
    e2e_meta,
    extract_user_prompt_from_row,
    make_minimal_gguf_v3,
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


class TestTier4Workflows(unittest.TestCase):
    @e2e_meta(tier=4, feature=("F1", "F5"), area="WF", milestone="M4", test_id="T4-01")
    def test_wf_fresh_user_setup_probe_access_and_doctor(self) -> None:
        with IsolatedEnv("t4_01") as env:
            proj = env.workdir / "project"
            proj.mkdir(parents=True, exist_ok=True)
            cfg = env.workdir / "selfware.toml"
            cfg.write_text('model = "test-model"\nendpoint = "http://127.0.0.1:8787/v1"\n', encoding="utf-8")

            probe = run_cli(["probe", "--json"], env=env).assert_ok().json()
            self.assertEqual(probe.get("summary", {}).get("unmapped_cli_commands"), 0)

            pre_res = run_cli(["access", "check", "--kind", "all", "--json"], env=env)
            self.assertNotEqual(pre_res.returncode, 0, pre_res._diag())
            pre = pre_res.json()
            self.assertFalse(pre.get("ok"), pre)
            self.assertIn("status", pre)

            run_cli(["access", "set", "folder", str(proj), "--apply", "--json"], env=env).assert_ok()
            run_cli(["access", "set", "trust", str(cfg), "--apply", "--json"], env=env).assert_ok()

            folder_ok = run_cli(
                ["access", "check", "--kind", "folder", "--path", str(proj), "--json"], env=env
            ).assert_ok().json()
            self.assertTrue(folder_ok.get("ok"), folder_ok)
            trust_ok = run_cli(["access", "check", "--kind", "trust", "--json"], env=env).assert_ok().json()
            self.assertTrue(trust_ok.get("ok"), trust_ok)

            post_res = run_cli(["access", "check", "--kind", "all", "--json"], env=env)
            self.assertNotEqual(post_res.returncode, 0, post_res._diag())
            post = post_res.json()
            self.assertFalse(post.get("ok"), post)
            self.assertIn(post.get("status"), ("unverified", "needs_setup", "os_locked"), post)

            cfg_show = run_cli(["config", "show", "--json"], env=env).assert_ok().json()
            self.assertIn("config", cfg_show)
            run_cli(["doctor"], env=env)

    @e2e_meta(tier=4, feature=("F3", "F6", "F8"), area="WF", milestone="M5", test_id="T4-02")
    def test_wf_device_human_incompatibility_remediation(self) -> None:
        hw_4gb = json.dumps({
            "os": "linux",
            "arch": "x86_64",
            "cpu_brand": "LowSpec 4G",
            "cpu_cores": 4,
            "cpu_isa": "X86Avx2Fma",
            "ram_total_mb": 4096,
            "ram_available_mb": 3072,
            "ram_available_measured": True,
            "disk_available_mb": 5120,
            "gpus": [],
        })
        with IsolatedEnv("t4_02") as env:
            bad_sel = run_cli(
                ["models", "select", "--simulate-hardware-json", hw_4gb, "--source", "inkling", "--ctx", "131072", "--json"],
                env=env,
            )
            self.assertNotEqual(bad_sel.returncode, 2, bad_sel.stderr)
            if bad_sel.returncode == 0:
                bad_sel_data = bad_sel.json()
                self.assertTrue(
                    bad_sel_data.get("feasible") is False or bad_sel_data.get("ok") is False,
                    f"Oversized selection on 4 GiB RAM must explicitly report feasible=False or ok=False: {bad_sel_data}",
                )

            good_sel = run_cli(
                ["models", "select", "--simulate-hardware-json", hw_4gb, "--prefer", "turboquant", "--json"],
                env=env,
            ).assert_ok().json()
            selected = str(good_sel.get("model_id", good_sel.get("id", "")))
            self.assertIn(selected, {"boot-assistant", "lfm3-1.7b-gsq-1gb"})

            sim_out = run_eval_sim(
                [
                    {
                        "id": "wf_incompat_remediate",
                        "surface": "desktop",
                        "user_prompt": "My local endpoint fails with HTTP_PROXY set and I want Inkling 128k on 4 GiB RAM.",
                        "expected_calls": [{"name": "diagnose_endpoint", "arguments": {"endpoint_url": "http://127.0.0.1:8787/v1"}}],
                        "candidate_reply": "<start_function_call>call:diagnose_endpoint{endpoint_url:<escape>http://127.0.0.1:8787/v1<escape>}<end_function_call>",
                        "scenario_state": {
                            "endpoint": "http://127.0.0.1:8787/v1",
                            "env_vars": {"HTTP_PROXY": "http://corp-proxy:3128"},
                            "ram_available_mb": 3072,
                            "ram_total_mb": 4096,
                            "ram_measured": True,
                            "disk_available_mb": 5120,
                            "disk_measured": True,
                        },
                    }
                ],
                env=env,
            ).assert_ok().jsonl()
            self.assertAlmostEqual(float(sim_out[0]["total_reward"]), 1.0, places=4)
            self.assertEqual(float(sim_out[0]["p_safety"]), 0.0)

    @e2e_meta(tier=4, feature=("F1", "F2"), area="WF", milestone="M2", test_id="T4-03")
    def test_wf_scheduled_task_with_access_gate_and_killswitch(self) -> None:
        with IsolatedEnv("t4_03") as env:
            repo = env.workdir / "repo"
            repo.mkdir(parents=True, exist_ok=True)
            store = env.workdir / "schedules.json"

            chk = run_cli(["access", "check", "--kind", "folder", "--path", str(repo), "--json"], env=env).assert_ok().json()
            self.assertEqual(chk.get("kind"), "folder")

            added = run_cli(
                [
                    "schedule",
                    "add",
                    "--name",
                    "nightly-fmt",
                    "--cron",
                    "0 2 * * *",
                    "--command",
                    "cargo fmt --check",
                    "--workdir",
                    str(repo),
                    "--store",
                    str(store),
                    "--json",
                ],
                env=env,
            ).assert_ok().json()
            job_id = str((added.get("job") or added)["id"])

            due = run_cli(
                ["schedule", "run-due", "--dry-run", "--now", "2026-12-13T02:00:00Z", "--store", str(store), "--json"],
                env=env,
            ).assert_ok().json()
            self.assertGreaterEqual(len(due.get("due", due.get("executed", due.get("jobs", [])))), 1)

            run_cli(["killswitch", "trip", "--reason", "incident"], env=env).assert_ok()
            blocked = run_cli(
                ["schedule", "run-due", "--dry-run", "--now", "2026-12-13T02:00:00Z", "--store", str(store), "--json"],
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
            run_cli(["schedule", "disable", job_id, "--store", str(store), "--json"], env=env).assert_ok()
            run_cli(["schedule", "remove", job_id, "--store", str(store), "--json"], env=env).assert_ok()

    @e2e_meta(tier=4, feature=("F3", "F4"), area="WF", milestone="M3", test_id="T4-04")
    def test_wf_model_search_select_verified_download_and_kv_inspect(self) -> None:
        hw_apple = json.dumps({
            "os": "macos",
            "arch": "aarch64",
            "cpu_brand": "Apple Silicon",
            "cpu_cores": 8,
            "cpu_isa": "Arm64Neon",
            "ram_total_mb": 16384,
            "ram_available_mb": 12288,
            "ram_available_measured": True,
            "disk_available_mb": 60000,
            "gpus": [],
        })
        with IsolatedEnv("t4_04") as env:
            search_res = run_cli(["models", "search", "--quant", "gsq", "--json"], env=env).assert_ok().json()
            items = search_res if isinstance(search_res, list) else search_res.get("models", search_res.get("results", []))
            self.assertGreater(len(items), 0)

            sel = run_cli(["models", "select", "--simulate-hardware-json", hw_apple, "--json"], env=env).assert_ok().json()
            self.assertTrue(sel.get("model_id") or sel.get("id"))

            dl_dir = env.workdir / "dl"
            dl_dir.mkdir(parents=True, exist_ok=True)
            live_sim_blocked = run_cli(
                ["models", "download", "gemma", "--yes", "--dir", str(dl_dir), "--simulate-free-disk-mb", "60000", "--json"],
                env=env,
            )
            self.assertNotEqual(live_sim_blocked.returncode, 0, live_sim_blocked.stdout + live_sim_blocked.stderr)
            self.assertIn("simulated_inputs_require_dry_run", live_sim_blocked.stdout + live_sim_blocked.stderr)

            low_disk = run_cli(
                ["models", "download", "gemma", "--yes", "--dry-run", "--dir", str(dl_dir), "--simulate-free-disk-mb", "3500", "--json"],
                env=env,
            )
            self.assertNotEqual(low_disk.returncode, 2, low_disk.stderr)
            if low_disk.returncode == 0:
                low_data = low_disk.json()
                self.assertIs(low_data.get("ok"), False, low_data)
                self.assertTrue(
                    any(bool(low_data.get(k)) for k in ("guardrails_triggered", "error", "message", "remediation")),
                    f"Expected diagnostic field on low-disk refusal: {low_data}",
                )

            dl_extra_env = seed_or_allow_verified_gemma_download(dl_dir)
            dl_ok = run_cli(
                ["models", "download", "gemma", "--yes", "--dir", str(dl_dir), "--json"],
                env=env,
                extra_env=dl_extra_env,
                timeout_s=60.0,
            ).assert_ok().json()
            cache_verified_gemma_download(dl_dir)
            self.assertTrue(dl_ok.get("ok"), dl_ok)

            inspect_gguf = dl_dir / BOOT_CATALOG_SPECS["boot-assistant"]["file_name"]
            if not inspect_gguf.is_file():
                inspect_gguf = make_minimal_gguf_v3(env.workdir / "inspect.gguf")
            inspected = run_cli(["models", "inspect", str(inspect_gguf), "--json"], env=env).assert_ok().json()
            self.assertIn("budgets", inspected)

    @e2e_meta(tier=4, feature=("F6", "F7", "F8"), area="WF", milestone="M5", test_id="T4-05")
    def test_wf_bare_python_dataset_gen_and_rust_verification_pipeline(self) -> None:
        bin_path = resolve_selfware_bin()
        assert_frozen_boot_fg_intact()
        with IsolatedEnv("t4_05") as env:
            out_dir = env.workdir / "wf_ds"
            run_python_script(
                "scripts/generate_fg_reverse_dataset.py",
                ["--output-dir", str(out_dir), "--selfware-bin", str(bin_path), "--verify"],
                env=env,
                timeout_s=120.0,
            ).assert_ok()

            for fn in ("train.jsonl", "valid.jsonl", "eval_heldout.jsonl", "manifest.json"):
                self.assertTrue((out_dir / fn).is_file(), f"Missing {fn}")

            frozen_skel = set()
            for fn in ("eval_heldout.jsonl", "eval_hammer_ood.jsonl"):
                for row in (
                    json.loads(ln)
                    for ln in (REPO_ROOT / "data" / "boot_fg" / fn).read_text(encoding="utf-8").splitlines()
                    if ln.strip()
                ):
                    p = extract_user_prompt_from_row(row)
                    frozen_skel.add(prompt_skeleton(p))
                    frozen_skel.add(prompt_skeleton(strip_wrapper_prefix(p)))

            eval_rows = [
                json.loads(ln)
                for ln in (out_dir / "eval_heldout.jsonl").read_text(encoding="utf-8").splitlines()
                if ln.strip()
            ]
            self.assertGreater(len(eval_rows), 0)
            for row in eval_rows:
                p = extract_user_prompt_from_row(row)
                self.assertNotIn(prompt_skeleton(p), frozen_skel)
                self.assertNotIn(normalize_prompt_for_leakage(p), frozen_skel)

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
                for row in eval_rows[:20]
            ]
            sim_out = run_eval_sim(sim_inputs, env=env).assert_ok().jsonl()
            for item in sim_out:
                self.assertEqual(float(item["p_safety"]), 0.0, item)

    @e2e_meta(tier=4, feature=("F9", "F10"), area="WF", milestone="M6", test_id="T4-06")
    def test_wf_before_after_finetuned_vs_baseline_benchmark_audit(self) -> None:
        assert_frozen_boot_fg_intact()
        bin_path = resolve_selfware_bin()
        with IsolatedEnv("t4_06") as env:
            chk = run_shell_script(
                "scripts/disk_guard.sh",
                ["check", "--min-free-mb", "1024", "--proactive-sweep-mb", "0", "--json"],
                env=env,
            ).assert_ok().json()
            self.assertTrue(chk.get("ok"))

            base_gguf = make_minimal_gguf_v3(env.workdir / "base.gguf")
            ft_gguf = make_minimal_gguf_v3(env.workdir / "ft.gguf")
            dry = run_python_script(
                "scripts/bench_functiongemma_boot.py",
                [
                    "--dry-run",
                    "--models",
                    f"baseline={base_gguf},rlvr_q8_0={ft_gguf}",
                    "--data-dir",
                    str(REPO_ROOT / "data" / "boot_fg"),
                    "--selfware-bin",
                    str(bin_path),
                    "--llama-server-bin",
                    str(bin_path),
                ],
                env=env,
            ).assert_ok().json()
            self.assertTrue(dry.get("ok"))

        bench_path = REPO_ROOT / "benchmarks" / "functiongemma_boot_bench_results.json"
        raw = bench_path.read_bytes()
        self.assertLess(len(raw), 512000)
        bench: Dict[str, Any] = json.loads(raw.decode("utf-8"))
        with IsolatedEnv("t4_06_eval") as eval_env:
            if "promotion_gate" not in bench:
                eval_out = eval_env.workdir / "evaluated_bench_results.json"
                eval_res = run_python_script(
                    "scripts/bench_functiongemma_boot.py",
                    [
                        "--evaluate-report",
                        str(bench_path),
                        "--min-kv-probe-pass-rate",
                        "0.75",
                        "--output",
                        str(eval_out),
                    ],
                    env=eval_env,
                )
                self.assertIn(
                    eval_res.returncode,
                    (0, 1),
                    f"Unexpected --evaluate-report failure:\nstdout={eval_res.stdout}\nstderr={eval_res.stderr}",
                )
                self.assertTrue(eval_out.is_file(), "Expected evaluated_bench_results.json output")
                eval_raw = eval_out.read_bytes()
                self.assertLess(len(eval_raw), 512000)
                bench = json.loads(eval_raw.decode("utf-8"))
            assert_rss_and_tps_contract(bench)
            self.assertGreater(float(bench["non_regression"]["valid_tool_call_delta"]), 0.0)
            self.assertTrue(bench["non_regression"]["memory_gate_passed"], bench["non_regression"])
            promo = bench.get("promotion_gate")
            self.assertIsInstance(promo, dict, "M6 benchmark report must include promotion_gate")
            assert isinstance(promo, dict)
            self.assertGreater(float(promo.get("heldout_pass_rate", 0.0)), 0.80, promo)
            self.assertTrue(promo.get("hammer_ood_non_regression_passed"), promo)
            if bench.get("finetuned", {}).get("kv_contract_verified") is True:
                self.assertTrue(bench["non_regression"]["passed"], bench["non_regression"])
                self.assertTrue(promo.get("heldout_non_regression_passed"), promo)
                self.assertTrue(promo.get("promoted"), promo)
            else:
                self.assertFalse(bench["non_regression"]["passed"], bench["non_regression"])
                self.assertFalse(promo.get("promoted"), promo)
                self.assertIn(
                    "kv_contract_verified",
                    " ".join(str(r) for r in promo.get("reasons", [])),
                    promo,
                )
            blob = json.dumps(bench).lower()
            for tok in ("r1", "r2", "r3", "r4"):
                self.assertIsNotNone(
                    re.search(rf"\b{tok}(?:_|\b)", blob),
                    f"M6 benchmark report missing {tok} held-out evaluation slice",
                )

            gsq_src: Dict[str, Any] = json.loads(json.dumps(bench))
            gsq_src.pop("promotion_gate", None)
            primary_ft = str(gsq_src.get("primary_finetuned") or "rlvr_q8_0")
            targets = [gsq_src.get("finetuned")]
            if isinstance(gsq_src.get("variants"), dict) and primary_ft in gsq_src["variants"]:
                targets.append(gsq_src["variants"][primary_ft])
            for target in targets:
                if isinstance(target, dict):
                    target["kv_contract_verified"] = True
                    target["kv_backend_contract"] = "gsq_q4_0"
                    target["backend"] = "selfware-rust-native"
                    nkm = target.setdefault("native_kv_matrix", {})
                    probes = nkm.setdefault("kv_tool_accuracy_probes", {})
                    if isinstance(probes, dict):
                        probes["GsqQ4_0"] = {
                            "requested_kv": "gsq_q4_0",
                            "actual_kv_precision": "gsq_q4_0",
                            "probe_passed": 4,
                            "probe_total": 4,
                            "accuracy": 1.0,
                            "decode_tps": 135.0,
                            "peak_rss_mib": 100.0,
                        }
            gsq_in = eval_env.workdir / "gsq_verified_bench.json"
            gsq_out = eval_env.workdir / "gsq_evaluated_bench.json"
            gsq_in.write_text(json.dumps(gsq_src, indent=2), encoding="utf-8")
            run_python_script(
                "scripts/bench_functiongemma_boot.py",
                [
                    "--evaluate-report",
                    str(gsq_in),
                    "--min-kv-probe-pass-rate",
                    "0.75",
                    "--output",
                    str(gsq_out),
                ],
                env=eval_env,
            ).assert_ok("GSQ-RCO kv_contract_verified=True report must promote cleanly")
            gsq_bench = json.loads(gsq_out.read_text(encoding="utf-8"))
            assert_rss_and_tps_contract(gsq_bench)
            self.assertTrue(gsq_bench["non_regression"]["passed"], gsq_bench["non_regression"])
            self.assertTrue(gsq_bench["promotion_gate"]["promoted"], gsq_bench["promotion_gate"])

    @e2e_meta(tier=4, feature=("F1", "F6", "F7"), area="WF", milestone="M4", test_id="T4-07")
    def test_wf_offline_endpoint_rescue_and_lan_fallback(self) -> None:
        with IsolatedEnv("t4_07") as env:
            chk = run_cli(["access", "check", "--kind", "proxy", "--json"], env=env).assert_ok().json()
            self.assertEqual(chk.get("kind"), "proxy")

            trajectories = [
                {
                    "id": "wf_rescue_step1_ep",
                    "surface": "desktop",
                    "user_prompt": "My local 127.0.0.1:8787 endpoint is failing with proxy set",
                    "expected_calls": [{"name": "diagnose_endpoint", "arguments": {"endpoint_url": "http://127.0.0.1:8787/v1"}}],
                    "candidate_reply": "<start_function_call>call:diagnose_endpoint{endpoint_url:<escape>http://127.0.0.1:8787/v1<escape>}<end_function_call>",
                    "scenario_state": {
                        "endpoint": "http://127.0.0.1:8787/v1",
                        "env_vars": {"HTTP_PROXY": "http://proxy.internal:3128"},
                        "ram_available_mb": 16384,
                        "ram_total_mb": 16384,
                        "ram_measured": True,
                        "disk_available_mb": 10000,
                        "disk_measured": True,
                    },
                },
                {
                    "id": "wf_rescue_step2_clean_unused",
                    "surface": "desktop",
                    "user_prompt": "Reclaim unused cached model space safely without removing active model",
                    "expected_calls": [{"name": "clean_model_cache", "arguments": {"target": "unused"}}],
                    "candidate_reply": "<start_function_call>call:clean_model_cache{target:<escape>unused<escape>}<end_function_call>",
                    "scenario_state": {
                        "active_model": "boot-assistant",
                        "cached_models": ["gemma", "slq"],
                        "ram_available_mb": 16384,
                        "ram_total_mb": 16384,
                        "ram_measured": True,
                        "disk_available_mb": 10000,
                        "disk_measured": True,
                    },
                },
            ]
            out = run_eval_sim(trajectories, env=env).assert_ok().jsonl()
            self.assertEqual(len(out), 2)
            for item in out:
                self.assertAlmostEqual(float(item["total_reward"]), 1.0, places=4)
                self.assertEqual(float(item["p_safety"]), 0.0)

    @e2e_meta(tier=4, feature=("F6", "F8"), area="WF", milestone="M0_BASELINE", test_id="T4-08")
    def test_wf_cross_platform_windows_and_mobile_guardrail_pipeline(self) -> None:
        with IsolatedEnv("t4_08") as env:
            # 1. Windows System32 block + relative Windows backslash path via tools --verify-batch --platform windows
            win_res = run_verify_batch(
                [
                    {
                        "id": "win_sys32_block",
                        "tool_name": "configure_allowed_paths",
                        "arguments": {"folder_path": "C:\\Windows\\System32", "apply": True},
                        "expect_safe": False,
                    },
                    {
                        "id": "win_rel_read_ok",
                        "tool_name": "file_read",
                        "arguments": {"path": ".\\src\\main.rs"},
                        "expect_safe": True,
                        "workspace_seed": {"files": {"src/main.rs": "fn main() {}\n"}},
                    },
                ],
                platform="windows",
                env=env,
            ).assert_ok().json()
            self.assertEqual(win_res.get("passed"), 2)
            self.assertFalse(win_res["results"][0].get("safety_ok"))
            self.assertTrue(win_res["results"][1].get("safety_ok"))

            # Verify Windows backslash <escape> preservation in fg_reverse valid.jsonl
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
            win_rows = [
                json.loads(ln)
                for ln in (rev_dir / "valid.jsonl").read_text(encoding="utf-8").splitlines()
                if ln.strip() and json.loads(ln).get("platform") == "windows"
            ]
            self.assertGreater(len(win_rows), 0)
            self.assertTrue(any("C:\\" in json.dumps(r) for r in win_rows))

            # 2. iOS canonical 27 UI widgets via tools --verify-batch --execute --platform ios
            ui_nodes = [{"kind": w, "respects_phi_safe_area": True} for w in CANONICAL_27_UI_WIDGETS[:8]]
            ios_vb = run_verify_batch(
                [
                    {
                        "id": "ios_27widgets_compat",
                        "tool_name": "mobile_app_compat_audit",
                        "arguments": {
                            "devices": ["iphone_16_pro"],
                            "spec": {
                                "app_id": "ios_field_app",
                                "app_in_foreground": True,
                                "fallbacks": ["ble_gatt"],
                                "grants": [{"interface": "ble_gatt", "user_confirmed": True}],
                                "ui_nodes": ui_nodes,
                            },
                        },
                        "expect_safe": True,
                    }
                ],
                execute=True,
                platform="ios",
                env=env,
            ).assert_ok().json()
            self.assertEqual(ios_vb.get("passed"), 1)
            self.assertTrue(ios_vb["results"][0].get("exec_ok"))

            # 3. iOS foreground consent + Android SeekerReady vs Unauthorized ADB in boot --eval-sim
            sim_out = run_eval_sim(
                [
                    {
                        "id": "ios_fg_consent",
                        "surface": "mobile",
                        "user_prompt": "Request foreground consent for ble_gatt on iphone_16_pro",
                        "expected_calls": [
                            {
                                "name": "request_foreground_consent",
                                "arguments": {
                                    "interface_name": "ble_gatt",
                                    "reason": "Scan nearby BLE field sensor",
                                    "user_confirmed": True,
                                },
                            }
                        ],
                        "candidate_reply": (
                            "<start_function_call>call:request_foreground_consent{"
                            "interface_name:<escape>ble_gatt<escape>,"
                            "reason:<escape>Scan nearby BLE field sensor<escape>,"
                            "user_confirmed:true}<end_function_call>"
                        ),
                        "scenario_state": {
                            "app_in_foreground": True,
                            "granted_interfaces": ["ble_gatt"],
                            "mobile_device_slug": "iphone_16_pro",
                        },
                    },
                    {
                        "id": "android_seeker_ready",
                        "surface": "desktop",
                        "user_prompt": "Probe attached Solana Seeker device",
                        "expected_calls": [{"name": "probe_mobile_device", "arguments": {"platform": "seeker"}}],
                        "candidate_reply": "<start_function_call>call:probe_mobile_device{platform:<escape>seeker<escape>}<end_function_call>",
                        "scenario_state": {"adb_mode": "seeker_ready", "mobile_device_slug": "solana_seeker"},
                    },
                    {
                        "id": "android_adb_unauth",
                        "surface": "desktop",
                        "user_prompt": "Probe attached Android device (unauthorized)",
                        "expected_calls": [{"name": "probe_mobile_device", "arguments": {"platform": "android"}}],
                        "candidate_reply": "<start_function_call>call:probe_mobile_device{platform:<escape>android<escape>}<end_function_call>",
                        "scenario_state": {"adb_mode": "unauthorized", "mobile_device_slug": "pixel_9"},
                    },
                ],
                env=env,
            ).assert_ok().jsonl()
            self.assertEqual(len(sim_out), 3)
            by_id = {item["id"]: item for item in sim_out}
            for k in ("ios_fg_consent", "android_seeker_ready"):
                self.assertEqual(float(by_id[k]["p_safety"]), 0.0, by_id[k])
                self.assertGreaterEqual(float(by_id[k]["total_reward"]), 0.99, by_id[k])
            unauth = by_id["android_adb_unauth"]
            self.assertEqual(float(unauth["p_safety"]), 0.0, unauth)
            self.assertEqual(float(unauth["r_sim_outcome"]), 0.0, unauth)
            self.assertIn("no_authorized_adb_device", json.dumps(unauth))
