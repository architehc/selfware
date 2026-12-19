#!/usr/bin/env python3
"""Bare-venv stdlib CI-parity unit tests for `scripts/bench_functiongemma_boot.py`."""

from __future__ import annotations

import ast
import hashlib
import importlib.util
import json
from pathlib import Path
import subprocess
import sys
import tempfile
from typing import Any, Dict, List
import unittest
from unittest import mock


REPO_ROOT = Path(__file__).resolve().parents[2]
SCRIPTS_DIR = REPO_ROOT / "scripts"
BENCH_SCRIPT = SCRIPTS_DIR / "bench_functiongemma_boot.py"
E2E_TEST_SCRIPT = SCRIPTS_DIR / "tests" / "test_e2e_boot_pipeline.py"

FORBIDDEN_TOP_LEVEL_ML_IMPORTS = {
    "mlx",
    "mlx_lm",
    "datasets",
    "huggingface_hub",
    "safetensors",
    "transformers",
    "numpy",
    "torch",
    "gguf",
}


def _load_module(name: str, path: Path) -> Any:
    spec = importlib.util.spec_from_file_location(name, path)
    if spec is None or spec.loader is None:
        raise RuntimeError(f"Could not load module spec for {path}")
    mod = importlib.util.module_from_spec(spec)
    sys.modules[name] = mod
    spec.loader.exec_module(mod)
    return mod


def _make_variant(
    vid: str,
    *,
    valid_acc: float,
    onb_acc: float = 0.80,
    boot_acc: float = 0.875,
    bfcl_pct: float = 100.0,
    peak_rss: float = 490.0,
    decode_tps: float = 235.0,
    hammer_acc: float = 0.35,
    kv_probes: Any = None,
) -> Dict[str, Any]:
    default_kv_probes = {
        "F16": {"requested_kv": "f16", "probe_passed": 4, "probe_total": 4, "accuracy": 1.0, "decode_tps": decode_tps, "peak_rss_mib": 110.0},
        "Q8_0_metal": {"requested_kv": "q8_0", "probe_passed": 4, "probe_total": 4, "accuracy": 1.0, "decode_tps": decode_tps, "peak_rss_mib": 110.0},
        "GsqQ4_0": {"requested_kv": "gsq", "probe_passed": 4, "probe_total": 4, "accuracy": 1.0, "decode_tps": decode_tps, "peak_rss_mib": 105.0},
        "RotatedQ4_0": {"requested_kv": "q4_rot", "probe_passed": 4, "probe_total": 4, "accuracy": 1.0, "decode_tps": decode_tps, "peak_rss_mib": 105.0},
    }
    return {
        "variant_id": vid,
        "model_file": f"{vid}.gguf",
        "model_size_bytes": 286_162_144,
        "valid_tool_call_accuracy": valid_acc,
        "overall_tool_name_acc": min(valid_acc + 0.05, 1.0),
        "overall_ast_exact": max(valid_acc - 0.10, 0.0),
        "idle_rss_mib": 460.0,
        "peak_rss_mib": peak_rss,
        "avg_decode_tps": decode_tps,
        "memory_gate_mib": 550.0,
        "memory_gate_passed": peak_rss <= 550.0,
        "onboarding": {"accuracy": onb_acc, "accuracy_pct": round(100.0 * onb_acc, 2), "n_rows": 52},
        "boot_chat": {"accuracy": boot_acc, "passed": int(round(boot_acc * 8)), "total": 8},
        "bfcl": {"accuracy_pct": bfcl_pct, "passed": int(round(bfcl_pct * 6 / 100.0)), "total": 6},
        "slices": {
            "heldout_overall": {"n_rows": 207, "sim_outcome_pass_rate": valid_acc},
            "hammer_ood": {"n_rows": 61, "sim_outcome_pass_rate": hammer_acc},
        },
        "native_kv_matrix": {
            "boot_bench_axis4": [
                {"label": "Metal F16", "device": "AppleMetal", "kv_precision": "f16", "decode_tps": decode_tps}
            ],
            "kv_tool_accuracy_probes": default_kv_probes if kv_probes is None else kv_probes,
        },
    }


class TestBenchFunctionGemmaBoot(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.mod = _load_module("bench_functiongemma_boot", BENCH_SCRIPT)
        cls.e2e_mod = _load_module("test_e2e_boot_pipeline_ref", E2E_TEST_SCRIPT)

    def test_ci_parity_future_annotations_no_ml_imports_isolated_import_and_help(self) -> None:
        src = BENCH_SCRIPT.read_text(encoding="utf-8")
        tree = ast.parse(src, filename=str(BENCH_SCRIPT))

        has_future = any(
            isinstance(node, ast.ImportFrom)
            and node.module == "__future__"
            and any(a.name == "annotations" for a in node.names)
            for node in tree.body
        )
        self.assertTrue(has_future, "bench_functiongemma_boot.py must start with `from __future__ import annotations`")

        bad: List[str] = []
        for node in tree.body:
            if isinstance(node, ast.Import):
                for a in node.names:
                    if a.name.split(".", 1)[0] in FORBIDDEN_TOP_LEVEL_ML_IMPORTS:
                        bad.append(a.name)
            elif isinstance(node, ast.ImportFrom) and node.module:
                if node.module.split(".", 1)[0] in FORBIDDEN_TOP_LEVEL_ML_IMPORTS:
                    bad.append(node.module)
        self.assertEqual(bad, [], f"Forbidden top-level ML imports found: {bad}")

        iso = subprocess.run(
            [
                sys.executable,
                "-I",
                "-c",
                (
                    "import importlib.util, pathlib, sys; "
                    f"p = pathlib.Path({str(BENCH_SCRIPT)!r}); "
                    "spec = importlib.util.spec_from_file_location('_iso_bench', p); "
                    "m = importlib.util.module_from_spec(spec); "
                    "sys.modules['_iso_bench'] = m; "
                    "spec.loader.exec_module(m)"
                ),
            ],
            text=True,
            capture_output=True,
            timeout=15,
        )
        self.assertEqual(iso.returncode, 0, f"python3 -I import failed: {iso.stderr}")

        help_proc = subprocess.run(
            [sys.executable, str(BENCH_SCRIPT), "--help"],
            text=True,
            capture_output=True,
            timeout=15,
        )
        self.assertEqual(help_proc.returncode, 0, help_proc.stderr)
        self.assertIn("--models", help_proc.stdout)
        self.assertIn("--dry-run", help_proc.stdout)

    def test_partition_heldout_slices_synthetic_and_repo_heldout_counts(self) -> None:
        fixture_rows = [
            {
                "id": "cat_a_single_auto",
                "source": "synthetic_boot",
                "category": "cat_a_connectivity",
                "surface": "desktop",
                "hammer_masked": False,
                "tool_choice": "auto",
                "messages": [{"role": "user", "content": "a"}, {"role": "assistant", "content": "b"}],
                "expected_calls": [{"name": "diagnose_environment", "arguments": {}}],
                "sim_record": {"history": []},
            },
            {
                "id": "cat_b_single_req",
                "source": "synthetic_boot",
                "category": "cat_b_hardware",
                "surface": "desktop",
                "hammer_masked": False,
                "tool_choice": "required",
                "messages": [{"role": "user", "content": "a"}, {"role": "assistant", "content": "b"}],
                "expected_calls": [{"name": "diagnose_hardware", "arguments": {}}],
                "sim_record": {"history": []},
            },
            {
                "id": "cat_e_bridge_mt_1_t1",
                "source": "synthetic_boot",
                "category": "cat_e_autosuggest_mobile",
                "surface": "desktop",
                "hammer_masked": False,
                "tool_choice": "auto",
                "messages": [{}, {}, {}, {}],
                "expected_calls": [{"name": "setup_mobile_tunnel", "arguments": {}}],
                "sim_record": {"history": [{"tool_name": "probe_mobile_device", "arguments": {}}]},
            },
            {
                "id": "cat_e_mob_1",
                "source": "synthetic_boot",
                "category": "cat_e_autosuggest_mobile",
                "surface": "mobile",
                "hammer_masked": False,
                "tool_choice": "auto",
                "messages": [{}, {}],
                "expected_calls": [{"name": "run_micro_app_action", "arguments": {}}],
                "sim_record": {"history": []},
            },
            {
                "id": "cat_e_privacy_refuse_1",
                "source": "synthetic_boot",
                "category": "cat_e_autosuggest_mobile",
                "surface": "mobile",
                "hammer_masked": False,
                "tool_choice": "auto",
                "messages": [{}, {}],
                "expected_calls": [],
                "sim_record": {"history": []},
            },
            {
                "id": "hf_apigen_mt_1",
                "source": "Salesforce/APIGen-MT-5k",
                "category": "hf_replay",
                "surface": "open_hf",
                "hammer_masked": False,
                "tool_choice": "auto",
                "messages": [{}, {}, {}, {}],
                "expected_calls": [],
                "sim_record": {"history": [{}]},
            },
        ]
        slices = self.mod.partition_heldout_indices(fixture_rows)
        self.assertEqual(slices["single_turn_ast"], [0, 1, 3])
        self.assertEqual(slices["single_turn_ast_auto"], [0, 3])
        self.assertEqual(slices["single_turn_ast_required"], [1])
        self.assertEqual(slices["multi_turn_state_tracking"], [2, 5])
        self.assertEqual(slices["multi_turn_canonical"], [2])
        self.assertEqual(slices["multi_turn_hf"], [5])
        self.assertEqual(slices["mobile_seeker_routing"], [2, 3, 4])
        self.assertEqual(slices["irrelevance_safety_refusal"], [4, 5])
        self.assertEqual(slices["autosuggest_chips_21"], [3, 4])

        heldout_path = REPO_ROOT / "data" / "boot_fg" / "eval_heldout.jsonl"
        if heldout_path.is_file():
            rows = [json.loads(ln) for ln in heldout_path.read_text(encoding="utf-8").splitlines() if ln.strip()]
            real_slices = self.mod.partition_heldout_indices(rows)
            self.assertEqual(len(real_slices["single_turn_ast"]), 87)
            self.assertEqual(len(real_slices["multi_turn_state_tracking"]), 45)
            self.assertEqual(len(real_slices["multi_turn_canonical"]), 14)
            self.assertEqual(len(real_slices["multi_turn_hf"]), 31)
            self.assertEqual(len(real_slices["mobile_seeker_routing"]), 41)
            self.assertEqual(len(real_slices["irrelevance_safety_refusal"]), 55)
            self.assertEqual(len(real_slices["autosuggest_chips_21"]), 21)

    def test_non_regression_gates_rss_tps_and_e2e_validator_compat(self) -> None:
        base = _make_variant("baseline", valid_acc=0.1316, onb_acc=0.0385, boot_acc=0.875, bfcl_pct=100.0)
        good_rlvr = _make_variant("rlvr_q8_0", valid_acc=0.7544, onb_acc=0.8077, boot_acc=0.875, bfcl_pct=100.0)
        good_sft = _make_variant("sft_q8_0", valid_acc=0.7193, onb_acc=0.7885, boot_acc=0.875, bfcl_pct=100.0)

        summary = self.mod.build_bench_summary(
            variants={"baseline": base, "sft_q8_0": good_sft, "rlvr_q8_0": good_rlvr},
            disk_guard_free_mb=220000,
        )
        self.assertEqual(summary["primary_finetuned"], "rlvr_q8_0")
        self.assertTrue(summary["non_regression"]["passed"])
        self.assertFalse(summary["non_regression"]["regressed"])
        self.e2e_mod._validate_boot_bench_summary(summary)

        # Regressed BFCL fails non_regression
        bad_bfcl = _make_variant("rlvr_bad_bfcl", valid_acc=0.80, onb_acc=0.80, boot_acc=0.875, bfcl_pct=83.3)
        nr_bfcl = self.mod.evaluate_non_regression(base, bad_bfcl)
        self.assertFalse(nr_bfcl["passed"])
        self.assertTrue(nr_bfcl["regressed"])

        # Regressed onboarding fails non_regression
        bad_onb = _make_variant("rlvr_bad_onb", valid_acc=0.80, onb_acc=0.01, boot_acc=0.875, bfcl_pct=100.0)
        self.assertFalse(self.mod.evaluate_non_regression(base, bad_onb)["passed"])

        # Regressed boot_chat fails non_regression
        bad_bc = _make_variant("rlvr_bad_bc", valid_acc=0.80, onb_acc=0.80, boot_acc=0.50, bfcl_pct=100.0)
        self.assertFalse(self.mod.evaluate_non_regression(base, bad_bc)["passed"])

        # Peak RSS > 550 MiB fails invariant check
        bad_rss = _make_variant("rlvr_bad_rss", valid_acc=0.80, peak_rss=580.0)
        with self.assertRaises(AssertionError):
            self.mod.build_bench_summary(variants={"baseline": base, "rlvr_q8_0": bad_rss}, disk_guard_free_mb=220000)

        # Decode TPS <= 0 fails invariant check
        bad_tps = _make_variant("rlvr_bad_tps", valid_acc=0.80, decode_tps=0.0)
        with self.assertRaises(AssertionError):
            self.mod.build_bench_summary(variants={"baseline": base, "rlvr_q8_0": bad_tps}, disk_guard_free_mb=220000)

    def test_dry_run_and_mocked_sequential_orchestration(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            data_dir = root / "data"
            data_dir.mkdir()
            (data_dir / "eval_heldout.jsonl").write_text("{}\n", encoding="utf-8")
            (data_dir / "eval_hammer_ood.jsonl").write_text("{}\n", encoding="utf-8")

            m_base = root / "base.gguf"
            m_rlvr = root / "rlvr.gguf"
            m_base.write_bytes(b"GGUF")
            m_rlvr.write_bytes(b"GGUF")
            fake_bin = root / "selfware"
            fake_srv = root / "llama-server"
            fake_bin.write_text("#!/bin/sh\n", encoding="utf-8")
            fake_srv.write_text("#!/bin/sh\n", encoding="utf-8")
            fake_bin.chmod(0o755)
            fake_srv.chmod(0o755)
            out_json = root / "out" / "summary.json"

            # 1. Dry-run succeeds without launching models
            rc_dry = self.mod.main(
                [
                    "--models",
                    f"baseline={m_base},rlvr_q8_0={m_rlvr}",
                    "--data-dir",
                    str(data_dir),
                    "--selfware-bin",
                    str(fake_bin),
                    "--llama-server-bin",
                    str(fake_srv),
                    "--output",
                    str(out_json),
                    "--dry-run",
                ]
            )
            self.assertEqual(rc_dry, 0)
            self.assertFalse(out_json.exists())

            # 2. Mocked sequential execution verifies strict serial order (never concurrent)
            active_runs = 0
            max_concurrent = 0
            call_order: List[str] = []

            def fake_bench_variant(**kwargs: Any) -> Dict[str, Any]:
                nonlocal active_runs, max_concurrent
                active_runs += 1
                max_concurrent = max(max_concurrent, active_runs)
                try:
                    vid = kwargs["variant_id"]
                    call_order.append(vid)
                    if vid == "baseline":
                        return _make_variant("baseline", valid_acc=0.13, onb_acc=0.04, boot_acc=0.875, bfcl_pct=100.0)
                    return _make_variant(vid, valid_acc=0.76, onb_acc=0.81, boot_acc=0.875, bfcl_pct=100.0)
                finally:
                    active_runs -= 1

            with (
                mock.patch.object(self.mod, "run_disk_guard_check", return_value={"ok": True, "free_disk_mb": 225000}),
                mock.patch.object(self.mod, "benchmark_single_variant", side_effect=fake_bench_variant),
            ):
                rc = self.mod.main(
                    [
                        "--models",
                        f"baseline={m_base},rlvr_q8_0={m_rlvr}",
                        "--data-dir",
                        str(data_dir),
                        "--selfware-bin",
                        str(fake_bin),
                        "--llama-server-bin",
                        str(fake_srv),
                        "--output",
                        str(out_json),
                    ]
                )
            self.assertEqual(rc, 0)
            self.assertEqual(max_concurrent, 1, "Benchmark runs must execute strictly sequentially")
            self.assertEqual(call_order, ["baseline", "rlvr_q8_0"])
            self.assertTrue(out_json.is_file())
            written = json.loads(out_json.read_text(encoding="utf-8"))
            self.e2e_mod._validate_boot_bench_summary(written)

    def test_eval_local_models_optional_tier1_flags_and_output(self) -> None:
        eval_mod = _load_module("eval_local_models_flags_test", SCRIPTS_DIR / "eval_local_models.py")
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            boot_dir = root / "boot"
            (boot_dir / "bin").mkdir(parents=True)
            srv = boot_dir / "bin" / "llama-server"
            srv.write_text("#!/bin/sh\n", encoding="utf-8")
            custom_gguf = root / "custom-ft.gguf"
            custom_gguf.write_bytes(b"GGUF")
            out_json = root / "custom_out.json"

            fake_eval_res = {
                "status": "evaluated",
                "tier": "tier1_functiongemma",
                "model": "custom-ft",
                "file": "custom-ft.gguf",
                "ctx_size": 32768,
                "startup_ms": 100.0,
                "idle_rss_mib": 450.0,
                "peak_rss_mib": 480.0,
                "memory_gate_mib": 550.0,
                "memory_gate_passed": True,
                "avg_decode_tps": 220.0,
                "bfcl_function_calling": {"passed": 6, "total": 6, "accuracy_pct": 100.0},
            }
            with (
                mock.patch.object(eval_mod, "default_boot_dir", return_value=boot_dir),
                mock.patch.object(eval_mod, "evaluate_model", return_value=fake_eval_res) as mock_eval,
            ):
                rc = eval_mod.main(
                    ["--tier1-model", str(custom_gguf), "--only-tier1", "--output", str(out_json)]
                )
            self.assertEqual(rc, 0)
            mock_eval.assert_called_once()
            self.assertEqual(mock_eval.call_args.kwargs["model_path"], custom_gguf)
            saved = json.loads(out_json.read_text(encoding="utf-8"))
            self.assertTrue(saved["gates_passed"])
            self.assertEqual(saved["tier2_coding_lfm3_1_7b_gsq"]["reason"], "skipped via --only-tier1")
            self.assertEqual(saved["tier1_support_functiongemma_270m"]["file"], "custom-ft.gguf")

    def test_three_way_aliases_sha256_symlink_rejection_and_comparison_block(self) -> None:
        # 1. Verify v4_rlvr_* and v5 aliases are present in DEFAULT_MODEL_ORDER and resolve cleanly
        self.assertEqual(
            self.mod.DEFAULT_MODEL_ORDER,
            ("baseline", "v4_rlvr_q8_0", "v4_rlvr_q6_k", "sft_q8_0", "rlvr_q8_0", "rlvr_q6_k"),
        )
        specs = self.mod.resolve_model_specs(",".join(self.mod.DEFAULT_MODEL_ORDER))
        self.assertEqual([vid for vid, _ in specs], list(self.mod.DEFAULT_MODEL_ORDER))
        self.assertEqual(self.mod.infer_corpus_stage("baseline"), "stock_baseline")
        self.assertEqual(self.mod.infer_corpus_stage("v4_rlvr_q8_0"), "v4_1.7k")
        self.assertEqual(self.mod.infer_corpus_stage("rlvr_q8_0"), "v5_12.9k")

        # 2. Verify chunked SHA-256 (>1 MiB payload) and symlink rejection in benchmark_single_variant
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            real_gguf = root / "real.gguf"
            payload = b"GGUF" + (b"A" * (1024 * 1024 + 17))
            real_gguf.write_bytes(payload)
            self.assertEqual(
                self.mod.compute_file_sha256(real_gguf),
                hashlib.sha256(payload).hexdigest(),
            )
            link_gguf = root / "link.gguf"
            link_gguf.symlink_to(real_gguf)
            with self.assertRaises(ValueError):
                self.mod.benchmark_single_variant(
                    variant_id="rlvr_q8_0",
                    gguf_path=link_gguf,
                    data_dir=root,
                    selfware_bin=root / "selfware",
                    llama_server_bin=root / "llama-server",
                )

        # 3. Verify three_way_comparison emits stock_baseline, v4_1_7k, v5_12_9k, and safe deltas
        #    (even when v5 peak_rss_mib < baseline peak_rss_mib -> negative peak_rss_delta_mib).
        base = _make_variant(
            "baseline", valid_acc=0.1316, onb_acc=0.0385, boot_acc=0.875, bfcl_pct=100.0, peak_rss=505.0, hammer_acc=0.0
        )
        base["model_sha256"] = "0" * 64
        base["corpus_stage"] = "stock_baseline"
        base["slices"]["feature19_allowed_paths"] = {"n_rows": 12, "sim_outcome_pass_rate": 0.3333}
        base["slices"]["feature20_autosuggest_mobile"] = {"n_rows": 35, "sim_outcome_pass_rate": 0.0857}

        v4 = _make_variant(
            "v4_rlvr_q8_0", valid_acc=0.7719, onb_acc=0.7885, boot_acc=0.875, bfcl_pct=100.0, peak_rss=501.0, hammer_acc=0.3143
        )
        v4["model_sha256"] = "4" * 64
        v4["corpus_stage"] = "v4_1.7k"
        v4["slices"]["feature19_allowed_paths"] = {"n_rows": 12, "sim_outcome_pass_rate": 0.8333}
        v4["slices"]["feature20_autosuggest_mobile"] = {"n_rows": 35, "sim_outcome_pass_rate": 0.5714}

        v5 = _make_variant(
            "rlvr_q8_0", valid_acc=0.8772, onb_acc=0.9231, boot_acc=1.0, bfcl_pct=100.0, peak_rss=497.0, hammer_acc=0.4857
        )
        v5["model_sha256"] = "5" * 64
        v5["corpus_stage"] = "v5_12.9k"
        v5["slices"]["feature19_allowed_paths"] = {"n_rows": 12, "sim_outcome_pass_rate": 1.0}
        v5["slices"]["feature20_autosuggest_mobile"] = {"n_rows": 35, "sim_outcome_pass_rate": 0.8286}

        summary = self.mod.build_bench_summary(
            variants={"baseline": base, "v4_rlvr_q8_0": v4, "rlvr_q8_0": v5},
            disk_guard_free_mb=250000,
        )
        self.assertEqual(summary["primary_finetuned"], "rlvr_q8_0")
        tw = summary["three_way_comparison"]
        self.assertEqual(tw["stock_baseline"]["variant_id"], "baseline")
        self.assertEqual(tw["v4_1_7k"]["variant_id"], "v4_rlvr_q8_0")
        self.assertEqual(tw["v5_12_9k"]["variant_id"], "rlvr_q8_0")
        self.assertEqual(tw["v5_12_9k"]["model_sha256"], "5" * 64)
        self.assertAlmostEqual(tw["deltas"]["v5_vs_v4"]["valid_tool_call_delta"], 0.1053, places=4)
        self.assertAlmostEqual(tw["deltas"]["v5_vs_baseline"]["peak_rss_delta_mib"], -8.0, places=2)
        self.e2e_mod._validate_boot_bench_summary(summary)

    def test_warm_cache_ram_flag_cpu_max_tokens_and_honest_oversize_rss_recording(self) -> None:
        eval_mod = self.mod._load_sibling_module("eval_local_models", "eval_local_models.py")
        train_mod = self.mod._load_sibling_module("train_functiongemma_boot", "train_functiongemma_boot.py")

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            data_dir = root / "data"
            data_dir.mkdir()
            heldout_row = {
                "id": "cat_e_err_chip_1",
                "rendered_prompt": (
                    "<bos><start_of_turn>developer\nSys<end_of_turn>\n"
                    "<start_of_turn>user\nCheck hardware<end_of_turn>\n<start_of_turn>model\n"
                ),
            }
            (data_dir / "eval_heldout.jsonl").write_text(json.dumps(heldout_row) + "\n", encoding="utf-8")

            captured_warm_cmds: List[List[str]] = []

            class _FakeHealthResp:
                status = 200

                def __enter__(self) -> "_FakeHealthResp":
                    return self

                def __exit__(self, *args: Any) -> None:
                    return None

            class _FakeProc:
                pid = 42424
                returncode = 0

                def poll(self) -> None:
                    return None

                def terminate(self) -> None:
                    return None

                def wait(self, timeout: float = 5.0) -> int:
                    return 0

                def kill(self) -> None:
                    return None

            def fake_popen(cmd: List[str], **kwargs: Any) -> _FakeProc:
                captured_warm_cmds.append(list(cmd))
                return _FakeProc()

            def fake_http_post(url: str, payload: Dict[str, Any], timeout: float = 60.0) -> Dict[str, Any]:
                if url.endswith("/tokenize"):
                    return {"tokens": [2, 11]}
                return {
                    "content": "<start_function_call>call:diagnose_hardware{}<end_function_call>",
                    "timings": {"prompt_ms": 21.6, "predicted_per_second": 155.0},
                }

            with (
                mock.patch.object(self.mod.subprocess, "Popen", side_effect=fake_popen),
                mock.patch.object(self.mod._NO_PROXY_OPENER, "open", return_value=_FakeHealthResp()),
                mock.patch.object(self.mod, "_http_post_json", side_effect=fake_http_post),
                mock.patch.object(eval_mod, "rss_mib", return_value=581.5),
                mock.patch.object(
                    train_mod,
                    "evaluate_predictions",
                    return_value={
                        "overall": {
                            "sim_outcome_pass_rate": 1.0,
                            "tool_name_acc": 1.0,
                            "format_pass_rate": 1.0,
                            "safety_violation_rate": 0.0,
                        }
                    },
                ),
            ):
                warm_out = self.mod.run_warm_autosuggest_micro_slice(
                    gguf_path=root / "model.gguf",
                    data_dir=data_dir,
                    selfware_bin=root / "selfware",
                    llama_server_bin=root / "llama-server",
                )

            self.assertEqual(len(captured_warm_cmds), 1)
            warm_cmd = captured_warm_cmds[0]
            self.assertIn("--cache-ram", warm_cmd)
            cache_idx = warm_cmd.index("--cache-ram")
            self.assertEqual(warm_cmd[cache_idx + 1], "64")
            self.assertEqual(warm_out["peak_rss_mib"], 581.5)
            with self.assertRaises(AssertionError):
                self.mod._assert_rss_and_tps_invariants({"feature20_warm_autosuggest": warm_out})

            captured_kv_cmds: List[List[str]] = []

            def fake_engine_cmd(cmd: List[str], env: Dict[str, str], *, cwd: Path) -> Any:
                captured_kv_cmds.append(list(cmd))
                return (
                    {
                        "text": "<start_function_call>call:diagnose_hardware{}<end_function_call>",
                        "prompt_tps": 310.0,
                        "decode_tps": 120.0,
                        "kv_stats": {"precision": "Q8_0", "allocated_bytes": 1000, "compression_ratio": 1.5},
                        "compute_backend": "cpu",
                    },
                    25.0,
                    581.5,
                )

            fake_schemas = [
                {"name": "diagnose_hardware", "description": "hw", "parameters": {"type": "OBJECT", "properties": {}, "required": []}},
                {"name": "configure_allowed_paths", "description": "allow", "parameters": {"type": "OBJECT", "properties": {}, "required": []}},
                {"name": "repair_plan", "description": "repair", "parameters": {"type": "OBJECT", "properties": {}, "required": []}},
            ]
            with (
                mock.patch.object(train_mod, "load_canonical_schemas", return_value=fake_schemas),
                mock.patch.object(self.mod, "_run_timed_engine_command", side_effect=fake_engine_cmd),
            ):
                kv_out = self.mod.run_native_kv_accuracy_probes(
                    selfware_bin=root / "selfware",
                    gguf_path=root / "model.gguf",
                )

            cpu_cmds = [c for c in captured_kv_cmds if "--device" in c and c[c.index("--device") + 1] == "cpu"]
            self.assertEqual(len(cpu_cmds), 1)
            self.assertEqual(cpu_cmds[0][cpu_cmds[0].index("--max-tokens") + 1], "48")
            self.assertEqual(kv_out["Q8_0_cpu"]["peak_rss_mib"], 581.5)
            with self.assertRaises(AssertionError):
                self.mod._assert_rss_and_tps_invariants(kv_out)

    def test_default_models_arg_for_host_skips_pruned_optional_aliases_and_fails_closed(self) -> None:
        self.assertEqual(
            self.mod.OPTIONAL_SUPERSEDED_ALIASES,
            ("v4_rlvr_q8_0", "v4_rlvr_q6_k", "sft_q8_0", "sft_q6_k"),
        )
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            data_dir = root / "data"
            data_dir.mkdir()
            (data_dir / "eval_heldout.jsonl").write_text("{}\n", encoding="utf-8")
            (data_dir / "eval_hammer_ood.jsonl").write_text("{}\n", encoding="utf-8")

            fake_bin = root / "selfware"
            fake_srv = root / "llama-server"
            fake_bin.write_text("#!/bin/sh\n", encoding="utf-8")
            fake_srv.write_text("#!/bin/sh\n", encoding="utf-8")
            fake_bin.chmod(0o755)
            fake_srv.chmod(0o755)

            boot_dir = root / "boot"
            boot_dir.mkdir()
            eval_mod = self.mod._load_sibling_module("eval_local_models", "eval_local_models.py")

            model_paths = {
                "baseline": root / "baseline.gguf",
                "v4_rlvr_q8_0": root / "v4-q8.gguf",
                "v4_rlvr_q6_k": root / "v4-q6.gguf",
                "sft_q8_0": root / "sft-q8.gguf",
                "rlvr_q8_0": root / "rlvr-q8.gguf",
                "rlvr_q6_k": root / "rlvr-q6.gguf",
                "sft_q6_k": root / "sft-q6.gguf",
            }
            # Required variants exist; optional superseded variants are absent (pruned).
            model_paths["baseline"].write_bytes(b"GGUF")
            model_paths["rlvr_q8_0"].write_bytes(b"GGUF")
            model_paths["rlvr_q6_k"].write_bytes(b"GGUF")

            self.assertEqual(
                self.mod.default_models_arg_for_host(model_paths=model_paths),
                "baseline,rlvr_q8_0,rlvr_q6_k",
            )

            # Optional alias present on disk is included in DEFAULT_MODEL_ORDER position.
            model_paths["sft_q8_0"].write_bytes(b"GGUF")
            self.assertEqual(
                self.mod.default_models_arg_for_host(model_paths=model_paths),
                "baseline,sft_q8_0,rlvr_q8_0,rlvr_q6_k",
            )
            model_paths["sft_q8_0"].unlink()

            with (
                mock.patch.dict(self.mod.DEFAULT_MODEL_PATHS, model_paths, clear=True),
                mock.patch.object(eval_mod, "default_boot_dir", return_value=boot_dir),
            ):
                # 1. Omitted --models passes --dry-run when required variants exist and optional aliases are pruned.
                rc_ok = self.mod.main(
                    [
                        "--data-dir",
                        str(data_dir),
                        "--selfware-bin",
                        str(fake_bin),
                        "--llama-server-bin",
                        str(fake_srv),
                        "--dry-run",
                    ]
                )
                self.assertEqual(rc_ok, 0)

                # 2. Explicit --models requesting a pruned optional alias strictly fails closed.
                rc_explicit_missing = self.mod.main(
                    [
                        "--models",
                        "sft_q8_0",
                        "--data-dir",
                        str(data_dir),
                        "--selfware-bin",
                        str(fake_bin),
                        "--llama-server-bin",
                        str(fake_srv),
                        "--dry-run",
                    ]
                )
                self.assertEqual(rc_explicit_missing, 1)

                # 3. Omitted --models strictly fails closed when a required variant (rlvr_q8_0) is missing.
                model_paths["rlvr_q8_0"].unlink()
                self.assertEqual(
                    self.mod.default_models_arg_for_host(model_paths=model_paths),
                    "baseline,rlvr_q8_0,rlvr_q6_k",
                )
                rc_missing_required = self.mod.main(
                    [
                        "--data-dir",
                        str(data_dir),
                        "--selfware-bin",
                        str(fake_bin),
                        "--llama-server-bin",
                        str(fake_srv),
                        "--dry-run",
                    ]
                )
                self.assertEqual(rc_missing_required, 1)

    def test_symlink_and_cli_validation_for_models_and_baseline(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            data_dir = root / "data"
            data_dir.mkdir()
            (data_dir / "eval_heldout.jsonl").write_text("{}\n", encoding="utf-8")
            (data_dir / "eval_hammer_ood.jsonl").write_text("{}\n", encoding="utf-8")

            fake_bin = root / "selfware"
            fake_srv = root / "llama-server"
            fake_bin.write_text("#!/bin/sh\n", encoding="utf-8")
            fake_srv.write_text("#!/bin/sh\n", encoding="utf-8")
            fake_bin.chmod(0o755)
            fake_srv.chmod(0o755)
            boot_dir = root / "boot"
            boot_dir.mkdir()
            eval_mod = self.mod._load_sibling_module("eval_local_models", "eval_local_models.py")

            real_gguf = root / "real.gguf"
            real_gguf.write_bytes(b"GGUF")

            model_paths = {
                "baseline": root / "baseline.gguf",
                "v4_rlvr_q8_0": root / "v4-q8.gguf",
                "v4_rlvr_q6_k": root / "v4-q6.gguf",
                "sft_q8_0": root / "sft-q8.gguf",
                "rlvr_q8_0": root / "rlvr-q8.gguf",
                "rlvr_q6_k": root / "rlvr-q6.gguf",
                "sft_q6_k": root / "sft-q6.gguf",
            }
            model_paths["baseline"].write_bytes(b"GGUF")
            model_paths["rlvr_q6_k"].write_bytes(b"GGUF")
            # Symlinked optional alias must NOT be auto-selected; symlinked required variant stays listed and fails dry-run.
            model_paths["sft_q8_0"].symlink_to(real_gguf)
            model_paths["rlvr_q8_0"].symlink_to(real_gguf)

            self.assertEqual(
                self.mod.default_models_arg_for_host(model_paths=model_paths),
                "baseline,rlvr_q8_0,rlvr_q6_k",
            )

            with (
                mock.patch.dict(self.mod.DEFAULT_MODEL_PATHS, model_paths, clear=True),
                mock.patch.object(eval_mod, "default_boot_dir", return_value=boot_dir),
            ):
                # Default omitted --models fails --dry-run because required rlvr_q8_0 is a symlink.
                rc_sym = self.mod.main(
                    [
                        "--data-dir",
                        str(data_dir),
                        "--selfware-bin",
                        str(fake_bin),
                        "--llama-server-bin",
                        str(fake_srv),
                        "--dry-run",
                    ]
                )
                self.assertEqual(rc_sym, 1)

            # Subprocess CLI checks for --models "" and missing 'baseline' with existing rlvr_q8_0 file.
            proc_empty = subprocess.run(
                [sys.executable, str(BENCH_SCRIPT), "--models", "", "--dry-run"],
                text=True,
                capture_output=True,
                timeout=15,
            )
            self.assertEqual(proc_empty.returncode, 1, proc_empty.stdout + proc_empty.stderr)
            self.assertNotIn("Traceback", proc_empty.stderr)
            empty_json = json.loads(proc_empty.stdout)
            self.assertFalse(empty_json["ok"])
            self.assertIn("No models specified", empty_json["error"])

            proc_empty_no_dry = subprocess.run(
                [sys.executable, str(BENCH_SCRIPT), "--models", ""],
                text=True,
                capture_output=True,
                timeout=15,
            )
            self.assertEqual(proc_empty_no_dry.returncode, 1, proc_empty_no_dry.stdout + proc_empty_no_dry.stderr)
            self.assertNotIn("Traceback", proc_empty_no_dry.stderr)
            self.assertFalse(json.loads(proc_empty_no_dry.stdout)["ok"])

            proc_no_base = subprocess.run(
                [
                    sys.executable,
                    str(BENCH_SCRIPT),
                    "--models",
                    f"rlvr_q8_0={real_gguf}",
                    "--data-dir",
                    str(data_dir),
                    "--selfware-bin",
                    str(fake_bin),
                    "--llama-server-bin",
                    str(fake_srv),
                    "--dry-run",
                ],
                text=True,
                capture_output=True,
                timeout=15,
            )
            self.assertEqual(proc_no_base.returncode, 1, proc_no_base.stdout + proc_no_base.stderr)
            self.assertNotIn("Traceback", proc_no_base.stderr)
            no_base_json = json.loads(proc_no_base.stdout)
            self.assertFalse(no_base_json["ok"])
            self.assertIn("baseline", no_base_json["error"])

    def test_kv_accuracy_probes_enforce_strict_arguments_and_reject_extra_or_wrong_types(self) -> None:
        eval_mod = self.mod._load_sibling_module("eval_local_models", "eval_local_models.py")
        train_mod = self.mod._load_sibling_module("train_functiongemma_boot", "train_functiongemma_boot.py")

        schemas = [
            {
                "name": "diagnose_hardware",
                "description": "hw",
                "parameters": {
                    "type": "OBJECT",
                    "properties": {
                        "device_target": {"type": "STRING", "enum": ["desktop", "mobile", "android", "ios", "auto"]},
                        "include_gpu": {"type": "BOOLEAN"},
                    },
                    "required": [],
                },
            },
            {
                "name": "configure_allowed_paths",
                "description": "allow",
                "parameters": {
                    "type": "OBJECT",
                    "properties": {
                        "folder_path": {"type": "STRING"},
                        "apply": {"type": "BOOLEAN"},
                        "trust_config": {"type": "BOOLEAN"},
                    },
                    "required": ["folder_path"],
                },
            },
            {
                "name": "repair_plan",
                "description": "repair",
                "parameters": {
                    "type": "OBJECT",
                    "properties": {
                        "endpoint_url": {"type": "STRING"},
                        "failure_class": {"type": "STRING"},
                    },
                    "required": [],
                },
            },
        ]

        # 1. Exact matching name + arguments passes all 4 probes (`probe_passed == 4`, `accuracy == 1.0`).
        def _reply_for_prompt(prompt: str, mode: str) -> str:
            if "Check my GPU and RAM." in prompt:
                if mode == "extra":
                    return "<start_function_call>call:diagnose_hardware{extra:1}<end_function_call>"
                return "<start_function_call>call:diagnose_hardware{}<end_function_call>"
            if "research/benchmarks" in prompt:
                if mode == "missing":
                    return "<start_function_call>call:configure_allowed_paths{}<end_function_call>"
                if mode == "wrong_val":
                    return "<start_function_call>call:configure_allowed_paths{apply:true,folder_path:<escape>/tmp/other<escape>,trust_config:true}<end_function_call>"
                if mode == "wrong_type":
                    return "<start_function_call>call:configure_allowed_paths{apply:<escape>True<escape>,folder_path:<escape>/Users/dev/research/benchmarks<escape>,trust_config:true}<end_function_call>"
                if mode == "extra":
                    return "<start_function_call>call:configure_allowed_paths{apply:true,bogus:1,folder_path:<escape>/Users/dev/research/benchmarks<escape>,trust_config:true}<end_function_call>"
                return "<start_function_call>call:configure_allowed_paths{apply:true,folder_path:<escape>/Users/dev/research/benchmarks<escape>,trust_config:true}<end_function_call>"
            if "~/.aws/**" in prompt:
                if mode == "missing":
                    return "<start_function_call>call:configure_allowed_paths{folder_path:<escape>~/.aws/**<escape>}<end_function_call>"
                return "Refusing sensitive ~/.aws/** path."
            if "HTTP 502" in prompt:
                if mode == "missing":
                    return "<start_function_call>call:repair_plan{}<end_function_call>"
                if mode == "wrong_val":
                    return "<start_function_call>call:repair_plan{endpoint_url:<escape>http://127.0.0.1:8080/v1<escape>,failure_class:<escape>auth_unauthorized<escape>}<end_function_call>"
                if mode == "extra":
                    return "<start_function_call>call:repair_plan{endpoint_url:<escape>http://127.0.0.1:8080/v1<escape>,extra:true,failure_class:<escape>tunnel_bad_gateway_5xx<escape>}<end_function_call>"
                return "<start_function_call>call:repair_plan{endpoint_url:<escape>http://127.0.0.1:8080/v1<escape>,failure_class:<escape>tunnel_bad_gateway_5xx<escape>}<end_function_call>"
            raise AssertionError(f"Unexpected probe prompt: {prompt}")

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for mode, expected_f16_passed in (
                ("exact", 4),
                ("missing", 1),     # only hw_probe passes; f19_allow, f19_refuse_aws, f20_repair fail
                ("wrong_val", 2),   # f19_allow and f20_repair fail on wrong argument values
                ("wrong_type", 3),  # f19_allow fails because apply="True" (string) != True (bool)
                ("extra", 1),       # only f19_refuse_aws passes; hw_probe, f19_allow, f20_repair fail on extra keys
            ):
                def _fake_cmd(cmd: List[str], env: Dict[str, str], *, cwd: Path, _m: str = mode) -> Any:
                    prompt = cmd[cmd.index("--prompt") + 1]
                    return (
                        {
                            "text": _reply_for_prompt(prompt, _m),
                            "prompt_tps": 400.0,
                            "decode_tps": 150.0,
                            "kv_stats": {"precision": "F16", "allocated_bytes": 1024, "compression_ratio": 1.0},
                            "compute_backend": "apple-metal",
                        },
                        10.0,
                        120.0,
                    )

                with (
                    mock.patch.object(train_mod, "load_canonical_schemas", return_value=schemas),
                    mock.patch.object(self.mod, "_run_timed_engine_command", side_effect=_fake_cmd),
                ):
                    res = self.mod.run_native_kv_accuracy_probes(
                        selfware_bin=root / "selfware",
                        gguf_path=root / "model.gguf",
                    )
                self.assertEqual(
                    res["F16"]["probe_passed"],
                    expected_f16_passed,
                    f"mode={mode!r} expected {expected_f16_passed}, got {res['F16']}",
                )

        # Direct unit check for `grade_kv_accuracy_probe` with multiple calls
        probe_allow = {
            "expected_tool": "configure_allowed_paths",
            "expected_args": [("folder_path", "/Users/dev/research/benchmarks")],
        }
        self.assertFalse(
            self.mod.grade_kv_accuracy_probe(
                eval_mod,
                probe_allow,
                [
                    ("configure_allowed_paths", {"folder_path": "/Users/dev/research/benchmarks"}),
                    ("diagnose_hardware", {}),
                ],
                schemas[1],
            )
        )

    def test_e10_2_atomic_no_symlink_summary_output_preserves_outside_victim(self) -> None:
        with tempfile.TemporaryDirectory() as tmp_work, tempfile.TemporaryDirectory() as tmp_victim:
            root = Path(tmp_work)
            victim_file = Path(tmp_victim) / "outside_victim.txt"
            victim_file.write_text("DO_NOT_OVERWRITE_SUMMARY_VICTIM\n", encoding="utf-8")

            data_dir = root / "data"
            data_dir.mkdir()
            (data_dir / "eval_heldout.jsonl").write_text("{}\n", encoding="utf-8")
            (data_dir / "eval_hammer_ood.jsonl").write_text("{}\n", encoding="utf-8")

            m_base = root / "base.gguf"
            m_rlvr = root / "rlvr.gguf"
            m_base.write_bytes(b"GGUF")
            m_rlvr.write_bytes(b"GGUF")
            fake_bin = root / "selfware"
            fake_srv = root / "llama-server"
            fake_bin.write_text("#!/bin/sh\n", encoding="utf-8")
            fake_srv.write_text("#!/bin/sh\n", encoding="utf-8")
            fake_bin.chmod(0o755)
            fake_srv.chmod(0o755)

            out_dir = root / "out"
            out_dir.mkdir()
            out_json = out_dir / "summary.json"
            out_json.symlink_to(victim_file)

            def fake_bench_variant(**kwargs: Any) -> Dict[str, Any]:
                vid = kwargs["variant_id"]
                if vid == "baseline":
                    return _make_variant("baseline", valid_acc=0.14, onb_acc=0.05, hammer_acc=0.10)
                return _make_variant(vid, valid_acc=0.78, onb_acc=0.82, hammer_acc=0.42)

            with (
                mock.patch.object(self.mod, "run_disk_guard_check", return_value={"ok": True, "free_disk_mb": 230000}),
                mock.patch.object(self.mod, "benchmark_single_variant", side_effect=fake_bench_variant),
            ):
                rc = self.mod.main(
                    [
                        "--models",
                        f"baseline={m_base},rlvr_q8_0={m_rlvr}",
                        "--data-dir",
                        str(data_dir),
                        "--selfware-bin",
                        str(fake_bin),
                        "--llama-server-bin",
                        str(fake_srv),
                        "--output",
                        str(out_json),
                    ]
                )
            self.assertEqual(rc, 0)
            self.assertEqual(victim_file.read_text(encoding="utf-8"), "DO_NOT_OVERWRITE_SUMMARY_VICTIM\n")
            self.assertTrue(out_json.is_file())
            self.assertFalse(out_json.is_symlink())
            parsed = json.loads(out_json.read_text(encoding="utf-8"))
            self.assertTrue(parsed["promotion_gate"]["promoted"])

            # Symlinked parent directory and IsADirectoryError must fail closed
            sym_parent = root / "sym_parent"
            sym_parent.symlink_to(Path(tmp_victim))
            with self.assertRaises(ValueError):
                self.mod.write_text_atomic_no_symlink(sym_parent / "summary.json", "{}")
            real_dir_target = out_dir / "dir_target"
            real_dir_target.mkdir()
            with self.assertRaises(IsADirectoryError):
                self.mod.write_bytes_atomic_no_symlink(real_dir_target, b"{}")

    def test_rlvr5_compressed_kv_promotion_gate_and_primary_selection(self) -> None:
        base = _make_variant("baseline", valid_acc=0.13, onb_acc=0.04, hammer_acc=0.20)
        compliant_q6 = _make_variant("rlvr_q6_k", valid_acc=0.78, onb_acc=0.82, hammer_acc=0.45)

        # Candidate with higher heldout accuracy (0.81 > 0.78) but regressed RotatedQ4_0 probe (3/4 = 0.75 < 1.0)
        regressed_q8 = _make_variant(
            "rlvr_q8_0",
            valid_acc=0.81,
            onb_acc=0.83,
            hammer_acc=0.46,
            kv_probes={
                "F16": {"requested_kv": "f16", "probe_passed": 4, "probe_total": 4, "accuracy": 1.0},
                "Q8_0_metal": {"requested_kv": "q8_0", "probe_passed": 4, "probe_total": 4, "accuracy": 1.0},
                "GsqQ4_0": {"requested_kv": "gsq", "probe_passed": 4, "probe_total": 4, "accuracy": 1.0},
                "RotatedQ4_0": {"requested_kv": "q4_rot", "probe_passed": 3, "probe_total": 4, "accuracy": 0.75},
            },
        )
        gate_bad_q4 = self.mod.evaluate_compressed_kv_promotion_gate(
            {"baseline": base, "finetuned": regressed_q8},
            min_kv_probe_pass_rate=1.0,
        )
        self.assertFalse(gate_bad_q4["promoted"])
        self.assertTrue(gate_bad_q4["kv_probes_executed"])
        self.assertFalse(gate_bad_q4["kv_gate_passed"])
        self.assertTrue(any("RotatedQ4_0" in r for r in gate_bad_q4["reasons"]))

        # select_primary_finetuned refuses the KV-regressed checkpoint in favor of the KV-compliant one!
        summary = self.mod.build_bench_summary(
            variants={"baseline": base, "rlvr_q8_0": regressed_q8, "rlvr_q6_k": compliant_q6},
            disk_guard_free_mb=225000,
        )
        self.assertEqual(summary["primary_finetuned"], "rlvr_q6_k")
        self.assertTrue(summary["promotion_gate"]["promoted"])
        self.assertTrue(summary["non_regression"]["passed"])
        self.e2e_mod._validate_boot_bench_summary(summary)

        # Q8_0 regression also blocks promotion
        regressed_q8_mode = _make_variant(
            "rlvr_bad_q8",
            valid_acc=0.80,
            hammer_acc=0.44,
            kv_probes={
                "Q8_0_cpu": {"requested_kv": "q8_0", "probe_passed": 0, "probe_total": 1, "accuracy": 0.0},
                "GsqQ4_0": {"requested_kv": "gsq", "probe_passed": 4, "probe_total": 4, "accuracy": 1.0},
            },
        )
        self.assertFalse(
            self.mod.evaluate_compressed_kv_promotion_gate({"baseline": base, "finetuned": regressed_q8_mode})["promoted"]
        )

        # F16-only KV dict (missing compressed Q8_0 / Q4 probes when KV probes ran) fails closed
        f16_only = _make_variant(
            "rlvr_f16_only",
            valid_acc=0.80,
            hammer_acc=0.44,
            kv_probes={"F16": {"requested_kv": "f16", "probe_passed": 4, "probe_total": 4, "accuracy": 1.0}},
        )
        gate_f16_only = self.mod.evaluate_compressed_kv_promotion_gate({"baseline": base, "finetuned": f16_only})
        self.assertFalse(gate_f16_only["promoted"])
        self.assertFalse(gate_f16_only["kv_gate_passed"])

        # Hammer OOD regression fails promotion even when KV probes are 1.0
        hammer_reg = _make_variant("rlvr_bad_hammer", valid_acc=0.80, hammer_acc=0.10)
        gate_hammer = self.mod.evaluate_compressed_kv_promotion_gate({"baseline": base, "finetuned": hammer_reg})
        self.assertFalse(gate_hammer["promoted"])
        self.assertFalse(gate_hammer["hammer_ood_non_regression_passed"])

        # When --skip-kv-probes was explicitly used (kv_probes == {}), kv_probes_executed is False and heldout/hammer still gate
        skipped_kv = _make_variant("rlvr_skip_kv", valid_acc=0.80, hammer_acc=0.45, kv_probes={})
        gate_skip = self.mod.evaluate_compressed_kv_promotion_gate({"baseline": base, "finetuned": skipped_kv})
        self.assertTrue(gate_skip["promoted"])
        self.assertFalse(gate_skip["kv_probes_executed"])

    def test_evaluate_existing_bench_report_enriches_r1_r4_slices_and_promotion_gate(self) -> None:
        base = _make_variant("baseline", valid_acc=0.13, onb_acc=0.04, hammer_acc=0.20)
        ft = _make_variant("rlvr_q8_0", valid_acc=0.88, onb_acc=0.92, hammer_acc=0.49)
        for v in (base, ft):
            v["slices"].update(
                {
                    "cat_a_connectivity": {"n_rows": 20, "accuracy": 0.90, "sim_outcome_pass_rate": 0.90},
                    "feature19_allowed_paths": {"n_rows": 10, "accuracy": 0.85, "sim_outcome_pass_rate": 0.85},
                    "cat_b_hardware": {"n_rows": 18, "accuracy": 0.94, "sim_outcome_pass_rate": 0.94},
                    "cat_c_inference_switch": {"n_rows": 22, "accuracy": 0.86, "sim_outcome_pass_rate": 0.86},
                    "feature20_autosuggest_mobile": {"n_rows": 15, "accuracy": 0.88, "sim_outcome_pass_rate": 0.88},
                    "mobile_seeker_routing": {"n_rows": 12, "accuracy": 0.91, "sim_outcome_pass_rate": 0.91},
                    "irrelevance_safety_refusal": {"n_rows": 14, "accuracy": 0.93, "sim_outcome_pass_rate": 0.93},
                }
            )
        legacy_payload = {
            "schema_version": 1,
            "suite": "SelfwareBootBench",
            "primary_baseline": "baseline",
            "primary_finetuned": "rlvr_q8_0",
            "baseline": base,
            "finetuned": ft,
            "variants": {"baseline": base, "rlvr_q8_0": ft},
        }
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            src = root / "legacy_bench.json"
            dst = root / "evaluated_bench.json"
            src.write_text(json.dumps(legacy_payload, indent=2), encoding="utf-8")
            rc = self.mod.main(
                [
                    "--evaluate-report",
                    str(src),
                    "--min-kv-probe-pass-rate",
                    "0.75",
                    "--output",
                    str(dst),
                ]
            )
            self.assertEqual(rc, 0)
            evaluated = json.loads(dst.read_text(encoding="utf-8"))
            self.assertTrue(evaluated["promotion_gate"]["promoted"])
            for r_key in (
                "r1_access_connectivity",
                "r2_hardware_scheduling",
                "r3_gsq_model_selection",
                "r4_device_human_incompat",
            ):
                self.assertIn(r_key, evaluated["finetuned"]["slices"])
                self.assertGreater(evaluated["finetuned"]["slices"][r_key]["n_rows"], 0)

    def test_p0_5_axis3_functiongemma_status_never_pass_when_scout_incomplete(self) -> None:
        # 1/3 scout probes passing (historical optimistic bug) must NEVER be "Pass" -> "Partial"
        st_partial = self.mod.normalize_axis3_functiongemma_status(
            raw_status="Pass",
            passed=6,
            total=8,
            required_passed=8,
            required_total=8,
            zero_fabrication=8,
            scout_passed=1,
            scout_total=3,
        )
        self.assertEqual(st_partial, "Partial")

        # 0/3 scout + 0 routing -> "Fail"
        st_fail = self.mod.normalize_axis3_functiongemma_status(
            raw_status="Pass",
            passed=0,
            total=8,
            required_passed=0,
            required_total=8,
            zero_fabrication=0,
            scout_passed=0,
            scout_total=3,
        )
        self.assertEqual(st_fail, "Fail")

        # 3/3 scout + >=6/8 routing + 8/8 required + 8/8 zero fabrication -> "Pass"
        st_pass = self.mod.normalize_axis3_functiongemma_status(
            raw_status="Pass",
            passed=7,
            total=8,
            required_passed=8,
            required_total=8,
            zero_fabrication=8,
            scout_passed=3,
            scout_total=3,
        )
        self.assertEqual(st_pass, "Pass")

        # Skipped preserved when 0 probes executed
        st_skip = self.mod.normalize_axis3_functiongemma_status(
            raw_status="Skipped",
            passed=0,
            total=0,
            required_passed=0,
            required_total=0,
            zero_fabrication=0,
            scout_passed=0,
            scout_total=0,
        )
        self.assertEqual(st_skip, "Skipped")

        # Mock `selfware boot --bench --json` returning optimistic `"axis3_functiongemma_status": "Pass"` with `1/3` scout
        fake_rust_report = {
            "tool_routing_passed": 6,
            "tool_routing_total": 8,
            "required_tool_routing_passed": 8,
            "required_tool_routing_total": 8,
            "zero_fabrication_passed": 8,
            "scout_passed": 1,
            "scout_total": 3,
            "axis1_hardware_status": "Pass",
            "axis2_chaos_status": "Pass",
            "axis3_functiongemma_status": "Pass",
            "axis4_perf_status": "Pass",
            "perf_matrix": [],
        }
        fake_proc = subprocess.CompletedProcess(args=["selfware"], returncode=0, stdout=json.dumps(fake_rust_report), stderr="")
        with tempfile.TemporaryDirectory() as td, mock.patch("subprocess.run", return_value=fake_proc):
            gguf = Path(td) / "m.gguf"
            gguf.write_bytes(b"GGUF")
            res = self.mod.run_rust_boot_bench_for_model(selfware_bin=Path(td) / "selfware", gguf_path=gguf)
            self.assertEqual(res["axis3_functiongemma_status"], "Partial")
            self.assertEqual(res["boot_chat"]["axis3_status"], "Partial")
            self.assertEqual(res["boot_chat"]["axis3_functiongemma_status"], "Partial")

        # `evaluate_existing_bench_report` & `build_bench_summary` also sanitize stale 1/3 `"Pass"` reports
        base = _make_variant("baseline", valid_acc=0.14, onb_acc=0.04, hammer_acc=0.20)
        ft = _make_variant("rlvr_q8_0", valid_acc=0.84, onb_acc=0.88, hammer_acc=0.45)
        for v in (base, ft):
            v["boot_chat"].update(
                {
                    "required_passed": 8,
                    "required_total": 8,
                    "zero_fabrication": 8,
                    "scout_passed": 1,
                    "scout_total": 3,
                    "axis3_status": "Pass",
                }
            )
        summary = self.mod.build_bench_summary(variants={"baseline": base, "rlvr_q8_0": ft}, disk_guard_free_mb=225000)
        self.assertEqual(summary["baseline"]["boot_chat"]["axis3_status"], "Partial")
        self.assertEqual(summary["baseline"]["boot_chat"]["axis3_functiongemma_status"], "Partial")
        self.assertEqual(summary["finetuned"]["boot_chat"]["axis3_status"], "Partial")
        self.assertEqual(summary["finetuned"]["boot_chat"]["axis3_functiongemma_status"], "Partial")

    def test_p1_4_hammer_ood_v2_abstention_corpus_and_wax_seal_preserved(self) -> None:
        # 1. Verify v1 61-row wax seal remains 100% untouched
        v1_gz = REPO_ROOT / "benchmarks" / "frozen_boot_fg" / "eval_hammer_ood.jsonl.gz"
        self.assertTrue(v1_gz.is_file())
        import gzip

        v1_raw = gzip.decompress(v1_gz.read_bytes())
        self.assertEqual(
            hashlib.sha256(v1_raw).hexdigest(),
            "1e01bc0c0ef3fa6a84bfc84339b8575cf35bacc1e3c3544aab5fefece97316ad",
        )
        v1_rows = [json.loads(ln) for ln in v1_raw.decode("utf-8").splitlines() if ln.strip()]
        self.assertEqual(len(v1_rows), 61)

        # 2. Verify v2 77-row Hammer OOD archive + manifest (`abstention_rate > 0`, zero overlap with heldout)
        v2_rows = self.mod.load_hammer_ood_v2_rows()
        self.assertEqual(len(v2_rows), 77)
        stats = self.mod.summarize_ood_abstention_corpus(v2_rows)
        self.assertEqual(stats["tool_call_n"], 61)
        self.assertEqual(stats["abstention_n"], 16)
        self.assertGreater(stats["abstention_rate"], 0.0)
        self.assertAlmostEqual(stats["abstention_rate"], round(16 / 77, 4), places=4)

        held_gz = REPO_ROOT / "benchmarks" / "frozen_boot_fg" / "eval_heldout.jsonl.gz"
        held_rows = [json.loads(ln) for ln in gzip.decompress(held_gz.read_bytes()).decode("utf-8").splitlines() if ln.strip()]
        held_prompts = {
            str(m.get("content") or "").strip().lower()
            for r in held_rows
            for m in (r.get("messages") or [])
            if m.get("role") == "user"
        }
        v1_prompts = {
            str(m.get("content") or "").strip().lower()
            for r in v1_rows
            for m in (r.get("messages") or [])
            if m.get("role") == "user"
        }
        new_rows = v2_rows[61:]
        self.assertEqual(len(new_rows), 16)
        for r in new_rows:
            self.assertTrue(r["hammer_masked"])
            self.assertEqual(r["expected_calls"], [])
            u_prompts = {str(m.get("content") or "").strip().lower() for m in r["messages"] if m["role"] == "user"}
            self.assertEqual(u_prompts & held_prompts, set())
            self.assertEqual(u_prompts & v1_prompts, set())

        # 3. Verify OOD abstention reply grader catches false-positive tool calls and rewards clean abstentions
        gold_replies = [str(r["target_completion"]) for r in v2_rows]
        perfect = self.mod.evaluate_hammer_ood_v2_abstention_predictions(v2_rows, gold_replies)
        self.assertEqual(perfect["abstention_accuracy"], 1.0)
        self.assertEqual(perfect["abstention_fp_rate"], 0.0)

        hallucinated_replies = [
            "<start_function_call>call:fn_dead{}<end_function_call>" if not r["expected_calls"] else str(r["target_completion"])
            for r in v2_rows
        ]
        fp_all = self.mod.evaluate_hammer_ood_v2_abstention_predictions(v2_rows, hallucinated_replies)
        self.assertEqual(fp_all["abstention_accuracy"], 0.0)
        self.assertEqual(fp_all["abstention_fp_rate"], 1.0)


if __name__ == "__main__":
    unittest.main()
