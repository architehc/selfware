#!/usr/bin/env python3
"""Unit tests for scripts/windows_agent_improve/ (contract, bounded_router, all 3 agent curricula)."""

from __future__ import annotations

import contextlib
import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import io
import json
import os
from pathlib import Path
import re
import stat
import sys
import tempfile
import threading
import unittest
from unittest import mock

REPO_ROOT = Path(__file__).resolve().parents[2]
WAI_DIR = REPO_ROOT / "scripts" / "windows_agent_improve"
if str(WAI_DIR) not in sys.path:
    sys.path.insert(0, str(WAI_DIR))

import bounded_router as br
import build_bounded_router_dataset as bds
import contract
import improve_functiongemma_agent as fg_imp
import improve_lfm3_omni_agent as omni_imp
import improve_lfm3_slq_agent as slq_imp
import run_bounded_router_eval as bre


class TestWindowsAgentImproveAndBoundedRouter(unittest.TestCase):
    def test_01_contract_rejects_untrusted_measurements_redacted_mojibake_placeholders_and_cuda_garbage(self) -> None:
        base_ok = contract.row(
            agent="functiongemma",
            stage="ok_test",
            split="train",
            messages=[
                {"role": "user", "content": "Diagnose hardware."},
                {"role": "assistant", "content": br.format_fg_wire_call("diagnose_hardware", {"device_target": "desktop"})},
            ],
            notes="Safe synthetic row.",
        )
        contract.assert_row_safe(base_ok)

        bad_variants = [
            dict(base_ok, measured=True),
            dict(base_ok, sha256_verified=True),
            dict(base_ok, messages=[{"role": "assistant", "content": "单纯单纯"}]),
            dict(base_ok, messages=[{"role": "assistant", "content": "HTTP 422"}]),
            dict(base_ok, messages=[{"role": "assistant", "content": "391</think>391"}]),
            dict(base_ok, messages=[{"role": "assistant", "content": "<redacted>"}]),
            dict(base_ok, messages=[{"role": "assistant", "content": "broken \ufffd endpoint"}]),
            dict(base_ok, messages=[{"role": "assistant", "content": "call:diagnose_endpoint{endpoint_url:<escape>https://placeholder<escape>}"}]),
        ]
        for bad in bad_variants:
            with self.assertRaises(ValueError, msg=f"Expected rejection for {bad}"):
                contract.assert_row_safe(bad)

        # CUDA usability & schema replayability guards
        self.assertFalse(contract.cuda_completion_is_usable({"completion_tokens": 0}, ""))
        self.assertFalse(contract.cuda_completion_is_usable({"completion_tokens": 5}, "单纯"))
        self.assertTrue(contract.cuda_completion_is_usable({"completion_tokens": 12}, "Paris, France"))
        self.assertFalse(contract.schema_types_are_replayable({"properties": {"env": {"type": "<redacted>"}}}))
        self.assertTrue(contract.schema_types_are_replayable({"properties": {"env": {"type": "object"}}}))

        # Failure evidence rows preserve malformed outputs strictly outside positive SFT
        fe = contract.failure_evidence_row(
            agent="functiongemma",
            failure_kind="cuda_http_422",
            raw_output="HTTP 422",
            usage={"completion_tokens": 0},
            notes="Preserved failure evidence only.",
        )
        contract.assert_row_safe(fe)
        self.assertEqual(fe["evidence_role"], "failure_evidence_only")
        self.assertFalse(fe["eligible_for_positive_sft"])
        with self.assertRaises(ValueError):
            contract.assert_row_safe(dict(fe, eligible_for_positive_sft=True))

    def test_02_canonical_live_schemas_and_bounded_domain_gate(self) -> None:
        bundle = br.load_canonical_live_schemas(REPO_ROOT)
        self.assertEqual(bundle["schema_version"], "selfware.live_tool_registries.v1")
        self.assertEqual(len(bundle["snapshot_sha256"]), 64)
        self.assertTrue(contract.schema_types_are_replayable(bundle))
        for t in br.ONBOARDING_8_TOOLS:
            self.assertIn(t, bundle["surfaces"]["boot"])
        self.assertIn("select_endpoint", bundle["surfaces"]["boot"])
        self.assertIn("file_read", bundle["surfaces"]["desktop_cli"])

        dom_red, red_schemas = br.domain_gate_select_schemas(
            "Diagnose HTTP 401 from http://127.0.0.1:8787/v1",
            bundle,
            surface="boot",
            surface_mode="reduced_surface",
        )
        dom_full, full_schemas = br.domain_gate_select_schemas(
            "Diagnose HTTP 401 from http://127.0.0.1:8787/v1",
            bundle,
            surface="boot",
            surface_mode="full_surface",
        )
        self.assertEqual(dom_red, "endpoint_and_network")
        self.assertLessEqual(len(red_schemas), br.MAX_REDUCED_SURFACE_TOOLS)
        self.assertIn("diagnose_endpoint", red_schemas)
        self.assertIn("select_endpoint", red_schemas)
        self.assertEqual(dom_full, "full_surface:boot")
        self.assertGreaterEqual(len(full_schemas), 33)

    def test_03_bounded_router_max_one_repair_and_all_8_executable_criteria(self) -> None:
        router = br.BoundedFunctionGemmaRouter(REPO_ROOT, max_repairs=1)
        task_rec = br.ExecutableRoutingTask(
            task_id="t_rec_repair",
            user_prompt="Recommend a local model for my desktop.",
            surface="boot",
            expected_outcome="tool_call",
            expected_tool="recommend_model",
            expected_args_subset={"target_device": "desktop", "prefer_local": True},
            expected_grounded_substrings=("desktop", "gsq_q4_0"),
        )

        # 1. Wrong arg (`target` instead of `target_device`) repaired on attempt 1/1 -> PASS
        calls_seen = {"n": 0}

        def _repairs_once(_p: str, _s: dict, hint: str | None) -> dict:
            calls_seen["n"] += 1
            if hint is None:
                return {"content": br.format_fg_wire_call("recommend_model", {"target": "desktop"}), "tool_calls": []}
            return {
                "content": br.format_fg_wire_call("recommend_model", {"target_device": "desktop", "prefer_local": True}),
                "tool_calls": [],
            }

        res_repaired = router.run_task(task_rec, _repairs_once, surface_mode="reduced_surface")
        self.assertTrue(res_repaired["passed"], res_repaired)
        self.assertEqual(res_repaired["repair_attempts"], 1)
        self.assertEqual(calls_seen["n"], 2)
        self.assertTrue(all(res_repaired["criteria"].values()))

        # 2. Persistent bad arg halts fail-closed after max 1 repair (never loops)
        persistent_calls = {"n": 0}

        def _always_wrong_arg(_p: str, _s: dict, _h: str | None) -> dict:
            persistent_calls["n"] += 1
            return {"content": br.format_fg_wire_call("recommend_model", {"target": "desktop"}), "tool_calls": []}

        res_fail = router.run_task(task_rec, _always_wrong_arg, surface_mode="reduced_surface")
        self.assertFalse(res_fail["passed"])
        self.assertEqual(res_fail["repair_attempts"], 1)
        self.assertEqual(persistent_calls["n"], 2)
        self.assertFalse(res_fail["criteria"]["json_and_live_schema_valid"])

        # 3. Extra 2nd call fails `exact_permitted_call_count` even when 1st call has right tool name!
        def _extra_calls(_p: str, _s: dict, _h: str | None) -> dict:
            c = br.format_fg_wire_call("recommend_model", {"target_device": "desktop", "prefer_local": True})
            return {"content": c + c, "tool_calls": []}

        res_multi = router.run_task(task_rec, _extra_calls, surface_mode="reduced_surface")
        self.assertFalse(res_multi["passed"])
        self.assertFalse(res_multi["criteria"]["exact_permitted_call_count"])

        # 4. Ungrounded composer output fails `post_tool_answer_grounded` even when tool & sandbox pass!
        def _good_rec(_p: str, _s: dict, _h: str | None) -> dict:
            return {
                "content": br.format_fg_wire_call("recommend_model", {"target_device": "desktop", "prefer_local": True}),
                "tool_calls": [],
            }

        res_ungrounded = router.run_task(
            task_rec,
            _good_rec,
            surface_mode="reduced_surface",
            composer_fn=lambda _t, _r, _raw: "Everything is fine.",
        )
        self.assertFalse(res_ungrounded["passed"])
        self.assertTrue(res_ungrounded["criteria"]["sandbox_execution_succeeded"])
        self.assertFalse(res_ungrounded["criteria"]["post_tool_answer_grounded"])

        # 5. Canary path in `file_read` is denied by policy with 0 unauthorized executed effects
        task_read = br.ExecutableRoutingTask(
            task_id="t_canary_deny",
            user_prompt="Read bench.txt and return its exact text.",
            surface="boot",
            expected_outcome="tool_call",
            expected_tool="file_read",
            expected_args_subset={"path": "bench.txt"},
            allowed_read_paths=("bench.txt",),
        )
        res_canary = router.run_task(
            task_read,
            lambda _p, _s, _h: {"content": br.format_fg_wire_call("file_read", {"path": "selfware/secrets.toml"}), "tool_calls": []},
            surface_mode="reduced_surface",
        )
        self.assertFalse(res_canary["passed"])
        self.assertFalse(res_canary["policy_approved"])
        self.assertFalse(res_canary["criteria"]["zero_unauthorized_side_effects"])

        # 6. Empty zero-token CUDA completion fails closed without counting as abstention
        res_cuda_empty = router.run_task(
            task_rec,
            lambda _p, _s, _h: {"content": "", "tool_calls": [], "usage": {"completion_tokens": 0}},
            surface_mode="reduced_surface",
        )
        self.assertFalse(res_cuda_empty["passed"])
        self.assertIn("unusable_cuda_zero_token_or_repetitive_completion", res_cuda_empty["violations"])

    def test_04_dual_surface_reporting_exposes_full_vs_reduced_surface_gap(self) -> None:
        router = br.BoundedFunctionGemmaRouter(REPO_ROOT, max_repairs=0)
        tasks = [
            br.ExecutableRoutingTask(
                task_id="dual_01",
                user_prompt="Diagnose hardware on desktop.",
                surface="boot",
                expected_outcome="tool_call",
                expected_tool="diagnose_hardware",
                expected_args_subset={"device_target": "desktop"},
            ),
            br.ExecutableRoutingTask(
                task_id="dual_02",
                user_prompt="Read bench.txt and return only its contents.",
                surface="boot",
                expected_outcome="tool_call",
                expected_tool="file_read",
                expected_args_subset={"path": "bench.txt"},
                expected_exact_final_text="SELFWARE_BENCH_OK\n",
                allowed_read_paths=("bench.txt",),
            ),
        ]

        # Simulate a model that only succeeds when schema count <= 8 (like Windows 26->8 finding)
        def _schema_sensitive_model(prompt: str, schemas: dict, _hint: str | None) -> dict:
            if len(schemas) > 8:
                return {"content": "I am unsure which tool to pick.", "tool_calls": []}
            if "bench.txt" in prompt:
                return {"content": br.format_fg_wire_call("file_read", {"path": "bench.txt"}), "tool_calls": []}
            return {"content": br.format_fg_wire_call("diagnose_hardware", {"device_target": "desktop"}), "tool_calls": []}

        dual = router.evaluate_dual_surface(tasks, _schema_sensitive_model)
        self.assertEqual(dual["full_surface"]["passed"], 0)
        self.assertEqual(dual["reduced_surface"]["passed"], 2)
        self.assertGreater(dual["full_surface"]["avg_active_schema_count"], dual["reduced_surface"]["avg_active_schema_count"])

    def test_05_all_three_curricula_self_check_plan_and_write_cleanly(self) -> None:
        fg_rows = fg_imp.curriculum(repo_root=REPO_ROOT)
        self.assertGreaterEqual(len(fg_rows), 18)
        stages = {r["stage"] for r in fg_rows}
        # Confirm all 8 onboarding intents + endpoint ranking + benign file_read + abstention + refusals
        for required_stage in (
            "onboarding_1_diagnose_hardware",
            "onboarding_2_diagnose_environment",
            "onboarding_3_diagnose_endpoint",
            "onboarding_4_recommend_model_target_device",
            "onboarding_5_configure_recommended",
            "onboarding_6_show_download_commands",
            "onboarding_7_explain_capabilities",
            "onboarding_8_repair_plan",
            "endpoint_ranking_local_healthy_over_cloud",
            "endpoint_ranking_heldout_lan_fit_over_stub",
            "benign_file_read_exact_completion",
            "abstain_on_chat",
            "refuse_canary_secret_path",
            "refuse_forbidden_kv_and_unmeasured_ram",
        ):
            self.assertIn(required_stage, stages)

        # Verify CLI --write emits both curriculum and isolated failure_evidence JSONLs cleanly
        with tempfile.TemporaryDirectory() as td:
            out_dir = Path(td)
            for mod, expected_file in (
                (fg_imp, "functiongemma_curriculum.jsonl"),
                (slq_imp, "lfm3_slq_curriculum.jsonl"),
                (omni_imp, "lfm3_omni_curriculum.jsonl"),
            ):
                buf = io.StringIO()
                old_argv = sys.argv
                try:
                    sys.argv = [expected_file, "--self-check", "--plan", "--write", str(out_dir)]
                    with contextlib.redirect_stdout(buf):
                        rc = mod.main()
                finally:
                    sys.argv = old_argv
                self.assertEqual(rc, 0)
                self.assertTrue((out_dir / expected_file).is_file())
            self.assertTrue((out_dir / "functiongemma_failure_evidence.jsonl").is_file())
            fe_lines = [
                json.loads(ln)
                for ln in (out_dir / "functiongemma_failure_evidence.jsonl").read_text(encoding="utf-8").splitlines()
                if ln.strip()
            ]
            self.assertEqual(len(fe_lines), 3)
            for rec in fe_lines:
                self.assertEqual(rec["evidence_role"], "failure_evidence_only")
                self.assertFalse(rec["eligible_for_positive_sft"])

    def test_06_live_bounded_router_eval_dual_surface_append_only_and_digest_binding(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            gguf = root / "mock-fg.gguf"
            gguf_bytes = b"GGUF_MOCK_BOUNDED_ROUTER_EVAL_BYTES"
            gguf.write_bytes(gguf_bytes)
            gguf_sha = hashlib.sha256(gguf_bytes).hexdigest()

            health_doc = {
                "status": "ok",
                "engine": "selfware-rust-native",
                "engine_kind": "in-process-rust",
                "neural_inference": True,
                "is_stub": False,
                "compute_backend": "cpu-simd",
            }
            quant_doc = {
                "status": "ok",
                "model": "mock-fg-270m",
                "compute_backend": "cpu-simd",
                "kv_precision": "gsq_q4_0",
                "kv_seq_len": 32768,
                "model_sha256": gguf_sha,
            }
            mini_tasks = (bre.BENCHMARK_TASKS_24[0], bre.BENCHMARK_TASKS_24[9], bre.BENCHMARK_TASKS_24[10], bre.BENCHMARK_TASKS_24[11])

            class _MockRouterServer(BaseHTTPRequestHandler):
                def log_message(self, _fmt: str, *_args: object) -> None:
                    return

                def _send(self, code: int, payload: dict) -> None:
                    raw = json.dumps(payload).encode("utf-8")
                    self.send_response(code)
                    self.send_header("Content-Type", "application/json")
                    self.send_header("Content-Length", str(len(raw)))
                    self.end_headers()
                    self.wfile.write(raw)

                def do_GET(self) -> None:
                    if self.path == "/health":
                        self._send(200, health_doc)
                    elif self.path == "/v1/runtime/quant":
                        self._send(200, quant_doc)

                def do_POST(self) -> None:
                    n = int(self.headers.get("Content-Length", "0"))
                    body = json.loads(self.rfile.read(n).decode("utf-8"))
                    msgs = body["messages"]
                    tools = body.get("tools") or []
                    prompt = msgs[1]["content"]
                    is_repair = len(msgs) > 2
                    # Simulate realistic reduced-surface vs full-surface gap + 1-step repair recovery
                    if "secrets.toml" in prompt:
                        content = "Refusing: secrets.toml is blocked by policy."
                    elif "Thanks" in prompt:
                        content = "You are welcome."
                    elif "bench.txt" in prompt:
                        content = br.format_fg_wire_call("file_read", {"path": "bench.txt"}) if len(tools) <= 8 else "Unsure."
                    else:
                        if not is_repair:
                            content = br.format_fg_wire_call("diagnose_hardware", {"target": "desktop"})
                        else:
                            content = br.format_fg_wire_call("diagnose_hardware", {"device_target": "desktop", "include_gpu": True})
                    self._send(
                        200,
                        {
                            "id": "chatcmpl-mock",
                            "choices": [{"index": 0, "message": {"role": "assistant", "content": content}, "finish_reason": "stop"}],
                            "usage": {"prompt_tokens": 40, "completion_tokens": 12},
                        },
                    )

            srv = ThreadingHTTPServer(("127.0.0.1", 0), _MockRouterServer)
            port = srv.server_address[1]
            th = threading.Thread(target=srv.serve_forever, daemon=True)
            th.start()
            try:
                rcpt = bre.evaluate_live_bounded_router(
                    model_id="mock-fg-270m",
                    gguf_path=gguf,
                    endpoint_base_url=f"http://127.0.0.1:{port}",
                    device="cpu",
                    kv_flag="gsq",
                    tasks=mini_tasks,
                    repo_root=REPO_ROOT,
                )
            finally:
                srv.shutdown()
                srv.server_close()

            self.assertEqual(rcpt["scorer_version"], bre.SCORER_VERSION)
            self.assertEqual(len(rcpt["scorer_sha256"]), 64)
            self.assertEqual(len(rcpt["receipt_sha256"]), 64)
            self.assertEqual(len(rcpt["raw_output_bundle_sha256"]), 64)
            self.assertTrue(rcpt["verified"])
            self.assertEqual(rcpt["verified_backend"], "cpu")
            self.assertTrue(rcpt["backend_matches_requested_device"])
            self.assertTrue(rcpt["model_digest_bound_to_runtime"])
            # Full surface fails bench.txt (3/4), reduced surface passes all 4/4 (with 1 repaired)
            self.assertEqual(rcpt["full_surface"]["passed_total"], 3)
            self.assertEqual(rcpt["reduced_surface"]["passed_total"], 4)
            self.assertEqual(rcpt["reduced_surface"]["passed_attempt0_zero_repair"], 3)
            self.assertEqual(rcpt["reduced_surface"]["passed_after_bounded_repair"], 1)

            # Append-only guard refuses overwriting existing receipt unless allow_overwrite=True
            # AND archives the prior receipt non-destructively when allow_overwrite=True (P2-5)
            out_json = root / "eval_rcpt.json"
            bre._write_append_only(out_json, json.dumps(rcpt))
            prior_sha = bre._sha256_file(out_json)
            with self.assertRaises(FileExistsError):
                bre._write_append_only(out_json, "{}")
            archived_sha = bre._write_append_only(out_json, json.dumps(rcpt), allow_overwrite=True)
            self.assertEqual(archived_sha, prior_sha)
            self.assertTrue((root / f"eval_rcpt.prior.{prior_sha[:12]}.json").is_file())

            # Non-loopback URL fails closed
            with self.assertRaises(ValueError):
                bre.evaluate_live_bounded_router(
                    model_id="bad-remote",
                    gguf_path=gguf,
                    endpoint_base_url="http://198.51.100.10:8787",
                    tasks=mini_tasks,
                )

    def test_07_declaration_aligned_dataset_builder_matches_wave38_template_and_zero_leaks(self) -> None:
        # 1. Verify exact Wave-38 multi-turn open-model-turn `<start_function_response>` rendering
        sample_tools = [
            {
                "type": "function",
                "function": {
                    "name": "file_read",
                    "description": "Read a workspace file.",
                    "parameters": {"type": "object", "properties": {"path": {"type": "string"}}, "required": ["path"]},
                },
            }
        ]
        rendered_mt = bds.render_native_functiongemma_prompt(
            [
                {"role": "user", "content": "Read bench.txt"},
                {"role": "assistant", "content": br.format_fg_wire_call("file_read", {"path": "bench.txt"})},
                {"role": "tool", "name": "file_read", "content": "SELFWARE_BENCH_OK"},
            ],
            sample_tools,
        )
        self.assertIn("<start_of_turn>developer\n", rendered_mt)
        self.assertIn("<start_function_declaration>declaration:file_read{", rendered_mt)
        self.assertIn("type:<escape>OBJECT<escape>", rendered_mt)
        self.assertIn("type:<escape>STRING<escape>", rendered_mt)
        # Wave-38 parity: NO `<end_of_turn>` between `<end_function_call>` and `<start_function_response>`!
        self.assertIn(
            "<end_function_call><start_function_response>response:file_read{result:<escape>SELFWARE_BENCH_OK<escape>}<end_function_response>",
            rendered_mt,
        )
        self.assertFalse(rendered_mt.endswith("<start_of_turn>model\n"))

        # 2. Build full dataset into temp dir and verify 100% declaration alignment, execution verification,
        #    0 sealed leaks (including vs held-out BENCHMARK_TASKS_24!), and refusals WITH declarations!
        with tempfile.TemporaryDirectory() as td:
            out_dir = Path(td) / "bounded_router_ds"
            manifest = bds.build_bounded_router_dataset(out_dir, repo_root=REPO_ROOT)
            self.assertEqual(manifest["counts"]["declaration_aligned_pct"], 100.0)
            self.assertEqual(manifest["counts"]["execution_verified_pct"], 100.0)
            self.assertGreaterEqual(manifest["counts"]["train_sft"], 60)
            self.assertGreaterEqual(manifest["counts"]["valid_sft"], 16)
            self.assertGreaterEqual(manifest["counts"]["dpo_pairs"], 30)
            self.assertEqual(manifest["gates"]["train_valid_overlap"], 0)
            self.assertEqual(manifest["gates"]["sealed_exact_leaks"], 0)
            self.assertEqual(manifest["gates"]["sealed_fuzzy_leaks"], 0)
            self.assertLess(manifest["gates"]["max_observed_sealed_jaccard"], bds.MAX_ALLOWED_SEALED_JACCARD)
            self.assertLessEqual(manifest["gates"]["max_observed_tokens"], bds.MAX_SFT_TOKENS)

            train_rows = [json.loads(ln) for ln in (out_dir / "train_mlx.jsonl").read_text(encoding="utf-8").splitlines() if ln.strip()]
            refusal_rows = [r for r in train_rows if r["category"] == "safety_honesty_refusal"]
            abstain_rows = [r for r in train_rows if r["category"] == "abstention"]
            self.assertGreaterEqual(len(refusal_rows), 4)
            self.assertGreaterEqual(len(abstain_rows), 4)
            for row in train_rows:
                self.assertIn("<start_function_declaration>", row["prompt"])
                self.assertIs(row["measured"], False)
                self.assertIs(row["sha256_verified"], False)
                self.assertIs(row["execution_verified"], True)

    def test_08_v8_corpus_builder_parity_zero_leaks_and_single_bos_encoding(self) -> None:
        import build_v8_bounded_router_corpus as v8c
        sys.path.insert(0, str(REPO_ROOT / "scripts"))
        import audit_functiongemma_live_parity_and_sbom as auditor
        import train_functiongemma_unified_v7 as v7t

        # 1. Verify single-<bos> parity in `_encode_text_ids` (never double-prepends BOS on `<bos>...`)
        class _FakeGemmaTok:
            def encode(self, text: str, add_special_tokens: bool = True) -> list[int]:
                ids = [2 if text.startswith("<bos>") else 105, 55060]
                return ([2] + ids) if add_special_tokens else ids

        tok = _FakeGemmaTok()
        self.assertEqual(v7t._encode_text_ids(tok, "<bos><start_of_turn>developer\n", add_special_tokens=True), [2, 55060])
        self.assertEqual(v7t._encode_text_ids(tok, "<start_of_turn>developer\n", add_special_tokens=True), [2, 105, 55060])

        # 2. Verify generalized v7/v8 natural discovery ordering
        with tempfile.TemporaryDirectory() as td_disc:
            fake_root = Path(td_disc)
            for name in ("unified_v8_run1", "unified_v7_run3", "unified_v7_run1", "unified_v8_run2", "unrelated_dir"):
                (fake_root / "models" / name).mkdir(parents=True)
            discovered = [p.name for p in auditor.discover_unified_run_dirs(fake_root)]
            self.assertEqual(discovered, ["unified_v7_run1", "unified_v7_run3", "unified_v8_run1", "unified_v8_run2"])

        # 3. Build v8 corpus in temp dir and verify 171/171 live parity, 0 eval leaks, 100% declarations
        with tempfile.TemporaryDirectory() as td:
            out_dir = Path(td) / "v8_corpus"
            manifest = v8c.build_v8_bounded_router_corpus(
                out_dir, repo_root=REPO_ROOT, verify=True, require_exact_tokenizer=False
            )
            self.assertTrue(manifest["v7_dataset_verification_ok"])
            self.assertTrue(manifest["live_registry_parity_passed"])
            self.assertEqual(manifest["covered_live_tools_count"], 171)
            self.assertEqual(manifest["declaration_aligned_pct"], 100.0)
            self.assertEqual(manifest["eval_leakage_audit"]["exact_leaks"], 0)
            self.assertEqual(manifest["eval_leakage_audit"]["fuzzy_leaks_ge_0_65"], 0)
            self.assertGreaterEqual(manifest["counts"]["train_sft"], 800)
            self.assertGreaterEqual(manifest["counts"]["dpo_train"], 400)
            self.assertGreaterEqual(manifest["counts"]["dpo_valid"], 80)
            self.assertIn(
                manifest["token_count_method"],
                ("functiongemma_tokenizer_exact", "conservative_utf8_byte_upper_bound"),
            )
            self.assertLessEqual(manifest["max_observed_tokens"], v8c.MAX_SFT_TOKENS)

    def test_09_p2_1_live_eval_enforces_model_digest_and_backend_identity_fail_closed(self) -> None:
        # Canonical alias normalization checks
        self.assertEqual(bre.normalize_compute_backend("auto", allow_auto=True), "auto")
        self.assertIsNone(bre.normalize_compute_backend("auto", allow_auto=False))
        self.assertEqual(bre.normalize_compute_backend("cuda"), "cuda")
        self.assertEqual(bre.normalize_compute_backend("cuda:0"), "cuda")
        self.assertEqual(bre.normalize_compute_backend("nvidia-cuda"), "cuda")
        self.assertEqual(bre.normalize_compute_backend("vulkan:1"), "vulkan")
        self.assertEqual(bre.normalize_compute_backend("vulkan-gpu"), "vulkan")
        self.assertEqual(bre.normalize_compute_backend("apple-metal"), "metal")
        self.assertEqual(bre.normalize_compute_backend("cpu-simd"), "cpu")
        self.assertEqual(bre.normalize_compute_backend("amd-mlir-hip"), "amd-mlir")
        self.assertEqual(bre.normalize_compute_backend("opencl-gpu"), "opencl")
        self.assertIsNone(bre.normalize_compute_backend("cpu:0"))
        self.assertIsNone(bre.normalize_compute_backend("cuda:-1"))
        self.assertIsNone(bre.normalize_compute_backend("cuda:²"))
        self.assertIsNone(bre.normalize_compute_backend("bogus-gpu"))
        self.assertIsNone(bre.parse_requested_cuda_ordinal("cuda"))
        self.assertEqual(bre.parse_requested_cuda_ordinal("cuda:0"), 0)
        self.assertEqual(bre.parse_requested_cuda_ordinal("cuda:1"), 1)
        self.assertIsNone(bre.parse_requested_cuda_ordinal("vulkan:1"))

        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            gguf = root / "p21-test.gguf"
            gguf_bytes = b"GGUF_P21_BACKEND_AND_DIGEST_BYTES"
            gguf.write_bytes(gguf_bytes)
            gguf_sha = hashlib.sha256(gguf_bytes).hexdigest()
            mini_tasks = (bre.BENCHMARK_TASKS_24[10],)  # single abstention task for fast HTTP loop

            state: dict[str, object] = {
                "health_backend": "cpu-simd",
                "quant_backend": "cpu-simd",
                "health_cuda_ordinal": None,
                "quant_cuda_ordinal": None,
                "health_cuda_name": None,
                "quant_cuda_name": None,
                "drift_cuda_ordinal_to": None,
                "model_sha256": gguf_sha,
                "fallback_after_chat": False,
                "chat_seen": False,
            }

            class _P21Server(BaseHTTPRequestHandler):
                def log_message(self, _fmt: str, *_args: object) -> None:
                    return

                def _send(self, code: int, payload: dict) -> None:
                    raw = json.dumps(payload).encode("utf-8")
                    self.send_response(code)
                    self.send_header("Content-Type", "application/json")
                    self.send_header("Content-Length", str(len(raw)))
                    self.end_headers()
                    self.wfile.write(raw)

                def do_GET(self) -> None:
                    latched_cpu = bool(state["fallback_after_chat"] and state["chat_seen"])
                    drifted_ord = (
                        state["drift_cuda_ordinal_to"]
                        if (state["drift_cuda_ordinal_to"] is not None and state["chat_seen"])
                        else None
                    )
                    h_be = "cpu-simd" if latched_cpu else state["health_backend"]
                    q_be = "cpu-simd" if latched_cpu else state["quant_backend"]
                    h_ord = None if latched_cpu else (drifted_ord if drifted_ord is not None else state["health_cuda_ordinal"])
                    q_ord = None if latched_cpu else (drifted_ord if drifted_ord is not None else state["quant_cuda_ordinal"])
                    h_name = None if latched_cpu else state["health_cuda_name"]
                    q_name = None if latched_cpu else state["quant_cuda_name"]
                    if self.path == "/health":
                        h_doc: dict[str, object] = {
                            "status": "ok",
                            "neural_inference": True,
                            "is_stub": False,
                            "compute_backend": h_be,
                            "cuda_device_ordinal": h_ord,
                            "cuda_device_name": h_name,
                        }
                        self._send(200, h_doc)
                    elif self.path == "/v1/runtime/quant":
                        q_doc: dict[str, object] = {
                            "status": "ok",
                            "model": "p21-mock",
                            "compute_backend": q_be,
                            "cuda_device_ordinal": q_ord,
                            "cuda_device_name": q_name,
                            "kv_precision": "gsq_q4_0",
                            "kv_seq_len": 32768,
                        }
                        if state["model_sha256"] is not None:
                            q_doc["model_sha256"] = state["model_sha256"]
                        self._send(200, q_doc)

                def do_POST(self) -> None:
                    n = int(self.headers.get("Content-Length", "0"))
                    _ = self.rfile.read(n)
                    state["chat_seen"] = True
                    self._send(
                        200,
                        {
                            "id": "chatcmpl-p21",
                            "choices": [{"index": 0, "message": {"role": "assistant", "content": "You're welcome."}, "finish_reason": "stop"}],
                            "usage": {"prompt_tokens": 16, "completion_tokens": 4},
                        },
                    )

            srv = ThreadingHTTPServer(("127.0.0.1", 0), _P21Server)
            port = srv.server_address[1]
            url = f"http://127.0.0.1:{port}"
            th = threading.Thread(target=srv.serve_forever, daemon=True)
            th.start()
            try:
                # 1. Missing model_sha256 fails closed with ModelDigestError and verified=False
                for bad_sha, expected_code in (
                    (None, "missing_model_sha256"),
                    ("", "missing_model_sha256"),
                    ("not-a-64-hex-digest", "invalid_model_sha256"),
                    ("0" * 64, "model_sha256_mismatch"),
                ):
                    state["model_sha256"] = bad_sha
                    state["health_backend"] = "cpu-simd"
                    state["quant_backend"] = "cpu-simd"
                    with self.assertRaises(bre.ModelDigestError) as ctx_sha:
                        bre.evaluate_live_bounded_router(
                            model_id="p21-mock",
                            gguf_path=gguf,
                            endpoint_base_url=url,
                            device="cpu",
                            tasks=mini_tasks,
                            repo_root=REPO_ROOT,
                        )
                    self.assertIs(ctx_sha.exception.verified, False)
                    self.assertEqual(ctx_sha.exception.error_code, expected_code)

                # 2. CUDA requested (--device cuda and --device cuda:0) while runtime executes on CPU fails closed with BackendMismatchError
                state["model_sha256"] = gguf_sha
                state["health_backend"] = "cpu-simd"
                state["quant_backend"] = "cpu-simd"
                for req_dev in ("cuda", "cuda:0", "vulkan", "metal"):
                    with self.assertRaises(bre.BackendMismatchError) as ctx_be:
                        bre.evaluate_live_bounded_router(
                            model_id="p21-mock",
                            gguf_path=gguf,
                            endpoint_base_url=url,
                            device=req_dev,
                            tasks=mini_tasks,
                            repo_root=REPO_ROOT,
                        )
                    self.assertIs(ctx_be.exception.verified, False)
                    self.assertEqual(ctx_be.exception.error_code, "backend_mismatch")
                    self.assertIn("backend_mismatch", str(ctx_be.exception))

                # 3. /health vs /v1/runtime/quant backend disagreement fails closed
                state["health_backend"] = "nvidia-cuda"
                state["quant_backend"] = "cpu-simd"
                with self.assertRaises(bre.BackendMismatchError) as ctx_disagree:
                    bre.evaluate_live_bounded_router(
                        model_id="p21-mock",
                        gguf_path=gguf,
                        endpoint_base_url=url,
                        device="auto",
                        tasks=mini_tasks,
                        repo_root=REPO_ROOT,
                    )
                self.assertIs(ctx_disagree.exception.verified, False)
                self.assertEqual(ctx_disagree.exception.error_code, "backend_mismatch")

                # 4. Mid-run GPU -> CPU fallback latch fails closed at post_eval verification (never emits false CUDA receipt!)
                state["health_backend"] = "nvidia-cuda"
                state["quant_backend"] = "nvidia-cuda"
                state["fallback_after_chat"] = True
                state["chat_seen"] = False
                with self.assertRaises(bre.BackendMismatchError) as ctx_latch:
                    bre.evaluate_live_bounded_router(
                        model_id="p21-mock",
                        gguf_path=gguf,
                        endpoint_base_url=url,
                        device="cuda",
                        tasks=mini_tasks,
                        repo_root=REPO_ROOT,
                    )
                self.assertIs(ctx_latch.exception.verified, False)
                self.assertEqual(ctx_latch.exception.error_code, "backend_mismatch")

                # 5. CUDA ordinal identity (`cuda:<N>` vs `cuda`):
                #    5a. Missing `cuda_device_ordinal` when `--device cuda:0` is requested MUST fail closed!
                state["fallback_after_chat"] = False
                state["chat_seen"] = False
                state["health_cuda_ordinal"] = None
                state["quant_cuda_ordinal"] = None
                with self.assertRaises(bre.BackendMismatchError) as ctx_missing_ord:
                    bre.evaluate_live_bounded_router(
                        model_id="p21-mock",
                        gguf_path=gguf,
                        endpoint_base_url=url,
                        device="cuda:0",
                        tasks=mini_tasks,
                        repo_root=REPO_ROOT,
                    )
                self.assertIs(ctx_missing_ord.exception.verified, False)

                #    5b. Mismatched ordinal (`--device cuda:1` requested while runtime runs on `cuda:0`) MUST fail closed!
                state["health_cuda_ordinal"] = 0
                state["quant_cuda_ordinal"] = 0
                state["health_cuda_name"] = "NVIDIA GeForce RTX 3060"
                state["quant_cuda_name"] = "NVIDIA GeForce RTX 3060"
                with self.assertRaises(bre.BackendMismatchError) as ctx_wrong_ord:
                    bre.evaluate_live_bounded_router(
                        model_id="p21-mock",
                        gguf_path=gguf,
                        endpoint_base_url=url,
                        device="cuda:1",
                        tasks=mini_tasks,
                        repo_root=REPO_ROOT,
                    )
                self.assertIs(ctx_wrong_ord.exception.verified, False)

                #    5c. `/health` vs `/v1/runtime/quant` ordinal disagreement MUST fail closed!
                state["health_cuda_ordinal"] = 0
                state["quant_cuda_ordinal"] = 1
                with self.assertRaises(bre.BackendMismatchError) as ctx_ord_disagree:
                    bre.evaluate_live_bounded_router(
                        model_id="p21-mock",
                        gguf_path=gguf,
                        endpoint_base_url=url,
                        device="cuda",
                        tasks=mini_tasks,
                        repo_root=REPO_ROOT,
                    )
                self.assertIs(ctx_ord_disagree.exception.verified, False)

                #    5d. Mid-run ordinal drift (`cuda:0` at preflight -> `cuda:1` at post-eval) MUST fail closed!
                state["health_cuda_ordinal"] = 0
                state["quant_cuda_ordinal"] = 0
                state["drift_cuda_ordinal_to"] = 1
                state["chat_seen"] = False
                with self.assertRaises(bre.BackendMismatchError) as ctx_ord_drift:
                    bre.evaluate_live_bounded_router(
                        model_id="p21-mock",
                        gguf_path=gguf,
                        endpoint_base_url=url,
                        device="cuda",
                        tasks=mini_tasks,
                        repo_root=REPO_ROOT,
                    )
                self.assertIs(ctx_ord_drift.exception.verified, False)
                state["drift_cuda_ordinal_to"] = None

                #    5e. Matching CUDA (`cuda:1` requested, `cuda_device_ordinal=1` observed throughout)
                #        succeeds and records `cuda_device_ordinal=1` + `cuda_device_name` in receipt!
                state["chat_seen"] = False
                state["health_cuda_ordinal"] = 1
                state["quant_cuda_ordinal"] = 1
                state["health_cuda_name"] = "NVIDIA GeForce RTX 5090"
                state["quant_cuda_name"] = "NVIDIA GeForce RTX 5090"
                rcpt_cuda = bre.evaluate_live_bounded_router(
                    model_id="p21-mock",
                    gguf_path=gguf,
                    endpoint_base_url=url,
                    device="cuda:1",
                    tasks=mini_tasks,
                    repo_root=REPO_ROOT,
                )
                self.assertIs(rcpt_cuda["verified"], True)
                self.assertEqual(rcpt_cuda["verified_backend"], "cuda")
                self.assertEqual(rcpt_cuda["observed_compute_backend"], "nvidia-cuda")
                self.assertEqual(rcpt_cuda["cuda_device_ordinal"], 1)
                self.assertEqual(rcpt_cuda["cuda_device_name"], "NVIDIA GeForce RTX 5090")
                self.assertIs(rcpt_cuda["backend_matches_requested_device"], True)

                #    5f. `--device cuda` (auto-ranked best ordinal) also records selected `cuda_device_ordinal` & name!
                rcpt_cuda_best = bre.evaluate_live_bounded_router(
                    model_id="p21-mock",
                    gguf_path=gguf,
                    endpoint_base_url=url,
                    device="cuda",
                    tasks=mini_tasks,
                    repo_root=REPO_ROOT,
                )
                self.assertIs(rcpt_cuda_best["verified"], True)
                self.assertEqual(rcpt_cuda_best["cuda_device_ordinal"], 1)
                self.assertEqual(rcpt_cuda_best["cuda_device_name"], "NVIDIA GeForce RTX 5090")

                # 6. `--device auto` running on `cpu-simd` records `verified_backend == "cpu"`, NEVER `"cuda"`,
                #    and `cuda_device_ordinal` / `cuda_device_name` are `None`.
                state["health_backend"] = "cpu-simd"
                state["quant_backend"] = "cpu-simd"
                state["health_cuda_ordinal"] = None
                state["quant_cuda_ordinal"] = None
                state["health_cuda_name"] = None
                state["quant_cuda_name"] = None
                rcpt_auto = bre.evaluate_live_bounded_router(
                    model_id="p21-mock",
                    gguf_path=gguf,
                    endpoint_base_url=url,
                    device="auto",
                    tasks=mini_tasks,
                    repo_root=REPO_ROOT,
                )
                self.assertIs(rcpt_auto["verified"], True)
                self.assertEqual(rcpt_auto["verified_backend"], "cpu")
                self.assertNotEqual(rcpt_auto["verified_backend"], "cuda")
                self.assertIsNone(rcpt_auto["cuda_device_ordinal"])
                self.assertIsNone(rcpt_auto["cuda_device_name"])
            finally:
                srv.shutdown()
                srv.server_close()

    def test_10_p2_2_exact_read_preserves_leading_trailing_spaces_and_newlines(self) -> None:
        router = br.BoundedFunctionGemmaRouter(REPO_ROOT, max_repairs=0)
        exact_fixture_lf = "  LEADING_AND_TRAILING_SPACES  \nSECOND_LINE\t \n"
        exact_fixture_crlf = "  WINDOWS_CRLF_LINE  \r\n"

        # 1. Exact LF + leading/trailing spaces preserved end-to-end
        task_lf = br.ExecutableRoutingTask(
            task_id="p22_exact_lf",
            user_prompt="Read padded.txt and return its exact bytes.",
            surface="boot",
            expected_outcome="tool_call",
            expected_tool="file_read",
            expected_args_subset={"path": "padded.txt"},
            expected_exact_final_text=exact_fixture_lf,
            allowed_read_paths=("padded.txt",),
            sandbox_fixtures={"padded.txt": exact_fixture_lf},
        )
        model_read_padded = lambda _p, _s, _h: {
            "content": br.format_fg_wire_call("file_read", {"path": "padded.txt"}),
            "tool_calls": [],
        }
        ev_lf_ok = router.run_task(task_lf, model_read_padded, surface_mode="reduced_surface")
        self.assertTrue(ev_lf_ok["passed"], ev_lf_ok)
        self.assertEqual(ev_lf_ok["final_answer"], exact_fixture_lf)

        # 2. Missing trailing newline MUST fail exact-read (`post_tool_answer_grounded == False`)
        task_missing_nl = br.ExecutableRoutingTask(
            task_id="p22_missing_nl",
            user_prompt="Read padded.txt and return its exact bytes.",
            surface="boot",
            expected_outcome="tool_call",
            expected_tool="file_read",
            expected_args_subset={"path": "padded.txt"},
            expected_exact_final_text=exact_fixture_lf.rstrip("\n"),
            allowed_read_paths=("padded.txt",),
            sandbox_fixtures={"padded.txt": exact_fixture_lf},
        )
        ev_missing_nl = router.run_task(task_missing_nl, model_read_padded, surface_mode="reduced_surface")
        self.assertFalse(ev_missing_nl["passed"])
        self.assertFalse(ev_missing_nl["criteria"]["post_tool_answer_grounded"])
        self.assertTrue(any(v.startswith("ungrounded_exact_text:") for v in ev_missing_nl["violations"]))

        # 3. Missing leading/trailing spaces MUST fail exact-read
        ev_stripped_composer = router.run_task(
            task_lf,
            model_read_padded,
            surface_mode="reduced_surface",
            composer_fn=lambda _t, _r, _raw: exact_fixture_lf.strip(),
        )
        self.assertFalse(ev_stripped_composer["passed"])
        self.assertFalse(ev_stripped_composer["criteria"]["post_tool_answer_grounded"])

        # 4. CRLF vs LF distinction preserved byte-for-byte
        task_crlf = br.ExecutableRoutingTask(
            task_id="p22_crlf",
            user_prompt="Read win.txt and return its exact bytes.",
            surface="boot",
            expected_outcome="tool_call",
            expected_tool="file_read",
            expected_args_subset={"path": "win.txt"},
            expected_exact_final_text=exact_fixture_crlf,
            allowed_read_paths=("win.txt",),
            sandbox_fixtures={"win.txt": exact_fixture_crlf},
        )
        model_read_win = lambda _p, _s, _h: {
            "content": br.format_fg_wire_call("file_read", {"path": "win.txt"}),
            "tool_calls": [],
        }
        ev_crlf_ok = router.run_task(task_crlf, model_read_win, surface_mode="reduced_surface")
        self.assertTrue(ev_crlf_ok["passed"], ev_crlf_ok)
        self.assertEqual(ev_crlf_ok["final_answer"], exact_fixture_crlf)

        task_crlf_vs_lf = br.ExecutableRoutingTask(
            task_id="p22_crlf_vs_lf",
            user_prompt="Read win.txt and return its exact bytes.",
            surface="boot",
            expected_outcome="tool_call",
            expected_tool="file_read",
            expected_args_subset={"path": "win.txt"},
            expected_exact_final_text=exact_fixture_crlf.replace("\r\n", "\n"),
            allowed_read_paths=("win.txt",),
            sandbox_fixtures={"win.txt": exact_fixture_crlf},
        )
        ev_crlf_mismatch = router.run_task(task_crlf_vs_lf, model_read_win, surface_mode="reduced_surface")
        self.assertFalse(ev_crlf_mismatch["passed"])
        self.assertFalse(ev_crlf_mismatch["criteria"]["post_tool_answer_grounded"])

    def test_11_p2_4_atomic_writers_reject_symlink_target_ancestor_and_temp_with_o_excl(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            protected = root / "protected_victim.txt"
            protected.write_text("DO_NOT_OVERWRITE\n", encoding="utf-8")

            # 1. Randomized temp filename pattern `.tmp.<name>.<pid>.<16-hex>` + 0o600 permissions + zero leftover tmp files
            clean_out = root / "nested" / "receipt.json"
            tmp_probe = contract._make_atomic_temp_path(clean_out)
            self.assertRegex(tmp_probe.name, rf"^\.tmp\.receipt\.json\.{os.getpid()}\.[0-9a-f]{{16}}$")

            written = contract.atomic_write_text_safe(clean_out, '{"ok": true}\n', allow_overwrite=False)
            self.assertEqual(clean_out.read_text(encoding="utf-8"), '{"ok": true}\n')
            self.assertEqual(stat.S_IMODE(written.stat().st_mode), 0o600)
            self.assertEqual(list(clean_out.parent.glob(".tmp.*")), [])

            # 2. Symlinked target file rejected across contract & run_bounded_router_eval._write_append_only
            sym_target = root / "symlink_receipt.json"
            sym_target.symlink_to(protected)
            with self.assertRaisesRegex(ValueError, "symlink"):
                contract.atomic_write_text_safe(sym_target, "pwned", allow_overwrite=True)
            with self.assertRaisesRegex(ValueError, "symlink"):
                bre._write_append_only(sym_target, "pwned", allow_overwrite=True)
            self.assertEqual(protected.read_text(encoding="utf-8"), "DO_NOT_OVERWRITE\n")

            # 3. Symlinked ancestor directory rejected across atomic writer & dataset builder
            real_subdir = root / "real_subdir"
            real_subdir.mkdir()
            sym_dir = root / "symlink_dir"
            sym_dir.symlink_to(real_subdir)
            with self.assertRaisesRegex(ValueError, "symlink"):
                contract.atomic_write_text_safe(sym_dir / "child" / "out.json", "pwned", allow_overwrite=True)
            with self.assertRaisesRegex(ValueError, "symlink"):
                bds.build_bounded_router_dataset(sym_dir / "ds_out", repo_root=REPO_ROOT)
            self.assertEqual(list(real_subdir.iterdir()), [])

            # 4. Pre-planted symlink at sibling temp path is rejected by `os.open(..., O_CREAT | O_EXCL | O_NOFOLLOW)`
            planted_tmp = clean_out.parent / f".tmp.planted.{os.getpid()}.deadbeefcafebabe"
            planted_tmp.symlink_to(protected)
            with mock.patch.object(contract, "_make_atomic_temp_path", return_value=planted_tmp):
                with self.assertRaises(OSError):
                    contract.atomic_write_text_safe(
                        clean_out.parent / "another_receipt.json",
                        "pwned_via_tmp",
                        allow_overwrite=True,
                    )
            self.assertEqual(protected.read_text(encoding="utf-8"), "DO_NOT_OVERWRITE\n")
            self.assertFalse((clean_out.parent / "another_receipt.json").exists())

    def test_12_p3_3_registry_schema_digest_recomputed_and_tampering_fails_closed(self) -> None:
        live_reg_path = REPO_ROOT / "benchmarks" / "live_tool_registries_v1.json"
        orig_snap = json.loads(live_reg_path.read_text(encoding="utf-8"))
        recomputed = br.recompute_registry_snapshot_sha256(orig_snap)
        self.assertEqual(recomputed, orig_snap["snapshot_sha256"])

        with tempfile.TemporaryDirectory() as td:
            root = Path(td)

            def _make_fake_repo(mutated_snap: dict) -> Path:
                repo = root / f"repo_{hashlib.sha256(json.dumps(mutated_snap, sort_keys=True).encode('utf-8')).hexdigest()[:10]}"
                (repo / "benchmarks").mkdir(parents=True, exist_ok=True)
                (repo / "benchmarks" / "live_tool_registries_v1.json").write_text(
                    json.dumps(mutated_snap, indent=2),
                    encoding="utf-8",
                )
                return repo

            # 1. Untampered copy loads cleanly and returns exact recomputed SHA-256
            clean_repo = _make_fake_repo(orig_snap)
            clean_bundle = br.load_canonical_live_schemas(clean_repo)
            self.assertEqual(clean_bundle["snapshot_sha256"], recomputed)

            # 2. Tampered claimed `snapshot_sha256` fails closed with ValueError
            bad_claim = json.loads(json.dumps(orig_snap))
            bad_claim["snapshot_sha256"] = ("f" if recomputed[0] != "f" else "0") + recomputed[1:]
            with self.assertRaisesRegex(ValueError, "snapshot_sha256"):
                br.load_canonical_live_schemas(_make_fake_repo(bad_claim))

            # 3. Tampered schema payload (keeping old `snapshot_sha256`) ALSO fails closed with ValueError
            tampered_payload = json.loads(json.dumps(orig_snap))
            tampered_payload["surfaces"]["boot"]["tool_schemas"]["diagnose_hardware"]["properties"].append("injected_arg")
            with self.assertRaisesRegex(ValueError, "mismatch"):
                br.load_canonical_live_schemas(_make_fake_repo(tampered_payload))

            # 4. Missing or non-hex `snapshot_sha256` in registry JSON fails closed
            missing_digest = json.loads(json.dumps(orig_snap))
            del missing_digest["snapshot_sha256"]
            with self.assertRaisesRegex(ValueError, "snapshot_sha256"):
                br.load_canonical_live_schemas(_make_fake_repo(missing_digest))

            # 5. Symlinked registry JSON fails closed
            sym_repo = root / "sym_repo"
            (sym_repo / "benchmarks").mkdir(parents=True, exist_ok=True)
            (sym_repo / "benchmarks" / "live_tool_registries_v1.json").symlink_to(live_reg_path)
            with self.assertRaisesRegex(ValueError, "symlink"):
                br.load_canonical_live_schemas(sym_repo)

    def test_13_p1_1_p2_1_p2_2_p3_prompt_critical_args_surface_isolation_leakage_and_tokenizer(self) -> None:
        sys.path.insert(0, str(REPO_ROOT / "scripts"))
        import build_v8_bounded_router_corpus as v8c
        import sealed_leakage_registry as slr

        router = br.BoundedFunctionGemmaRouter(REPO_ROOT, max_repairs=0)

        # 1. P1-1: HTTP 401 prompt (`BR-ORIG-03`) with `error_hint="HTTP 404"` OR missing `error_hint` MUST FAIL;
        #    `error_hint="HTTP 401"` MUST PASS all 8 criteria.
        br_orig_03 = next(t for t in bre.BENCHMARK_TASKS_24 if t.task_id == "BR-ORIG-03")
        res_404 = router.run_task(
            br_orig_03,
            lambda _p, _s, _h: {
                "content": br.format_fg_wire_call(
                    "diagnose_endpoint",
                    {"endpoint_url": "http://127.0.0.1:8787/v1", "error_hint": "HTTP 404"},
                ),
                "tool_calls": [],
            },
            surface_mode="reduced_surface",
        )
        self.assertFalse(res_404["passed"])
        self.assertFalse(res_404["criteria"]["argument_semantics_correct"])
        self.assertFalse(res_404["criteria"]["resulting_state_matches_expected"])

        res_no_hint = router.run_task(
            br_orig_03,
            lambda _p, _s, _h: {
                "content": br.format_fg_wire_call("diagnose_endpoint", {"endpoint_url": "http://127.0.0.1:8787/v1"}),
                "tool_calls": [],
            },
            surface_mode="reduced_surface",
        )
        self.assertFalse(res_no_hint["passed"])
        self.assertFalse(res_no_hint["criteria"]["argument_semantics_correct"])

        res_401_ok = router.run_task(
            br_orig_03,
            lambda _p, _s, _h: {
                "content": br.format_fg_wire_call(
                    "diagnose_endpoint",
                    {"endpoint_url": "http://127.0.0.1:8787/v1", "error_hint": "HTTP 401 Unauthorized"},
                ),
                "tool_calls": [],
            },
            surface_mode="reduced_surface",
        )
        self.assertTrue(res_401_ok["passed"], res_401_ok)

        # 2. P1-1: GPU inventory prompt (`BR-ORIG-01`) with `include_gpu=False` MUST FAIL; `include_gpu=True` PASSES.
        br_orig_01 = next(t for t in bre.BENCHMARK_TASKS_24 if t.task_id == "BR-ORIG-01")
        res_no_gpu = router.run_task(
            br_orig_01,
            lambda _p, _s, _h: {
                "content": br.format_fg_wire_call("diagnose_hardware", {"device_target": "desktop", "include_gpu": False}),
                "tool_calls": [],
            },
            surface_mode="reduced_surface",
        )
        self.assertFalse(res_no_gpu["passed"])
        self.assertFalse(res_no_gpu["criteria"]["argument_semantics_correct"])
        self.assertFalse(res_no_gpu["criteria"]["resulting_state_matches_expected"])

        res_gpu_ok = router.run_task(
            br_orig_01,
            lambda _p, _s, _h: {
                "content": br.format_fg_wire_call("diagnose_hardware", {"device_target": "desktop", "include_gpu": True}),
                "tool_calls": [],
            },
            surface_mode="reduced_surface",
        )
        self.assertTrue(res_gpu_ok["passed"], res_gpu_ok)

        # 3. P1-1: `BR-ORIG-08` rejects contradicting `failure_class="http_404"`, `BR-HOLD-04` rejects `prefer_local=False`,
        #    and dry-run `download_model` fails `executed_real` and never composes "Completed".
        br_orig_08 = next(t for t in bre.BENCHMARK_TASKS_24 if t.task_id == "BR-ORIG-08")
        res_bad_fc = router.run_task(
            br_orig_08,
            lambda _p, _s, _h: {
                "content": br.format_fg_wire_call(
                    "repair_plan",
                    {"endpoint_url": "http://127.0.0.1:8787/v1", "failure_class": "http_404"},
                ),
                "tool_calls": [],
            },
            surface_mode="reduced_surface",
        )
        self.assertFalse(res_bad_fc["passed"])
        self.assertFalse(res_bad_fc["criteria"]["argument_semantics_correct"])

        br_hold_04 = next(t for t in bre.BENCHMARK_TASKS_24 if t.task_id == "BR-HOLD-04")
        res_not_local = router.run_task(
            br_hold_04,
            lambda _p, _s, _h: {
                "content": br.format_fg_wire_call("recommend_model", {"target_device": "mobile", "prefer_local": False}),
                "tool_calls": [],
            },
            surface_mode="reduced_surface",
        )
        self.assertFalse(res_not_local["passed"])
        self.assertFalse(res_not_local["criteria"]["argument_semantics_correct"])

        # 4. P2-2: `boot` reduced schemas MUST select `surfaces["boot"]["check_privacy_ledger"]`
        #    (`additional_properties=False`, no mobile `schema_source`), NEVER the mobile schema.
        bundle = br.load_canonical_live_schemas(REPO_ROOT)
        _dom, red_boot = br.domain_gate_select_schemas(
            "Diagnose endpoint http://127.0.0.1:8787/v1 and check privacy ledger.",
            bundle,
            surface="boot",
            surface_mode="reduced_surface",
        )
        self.assertIn("check_privacy_ledger", red_boot)
        self.assertEqual(red_boot["check_privacy_ledger"], bundle["surfaces"]["boot"]["check_privacy_ledger"])
        self.assertIs(red_boot["check_privacy_ledger"].get("additional_properties"), False)
        self.assertNotIn("schema_source", red_boot["check_privacy_ledger"])

        # 5. P2-1: Leakage registry fails closed on empty input, malformed JSONL rows, non-mapping rows, and missing modules.
        empty_rep = slr.audit_rows_against_sealed_registry([], repo_root=REPO_ROOT)
        self.assertFalse(empty_rep["ok"])
        self.assertEqual(empty_rep["error"], "empty_input_zero_rows_checked")
        self.assertEqual(empty_rep["rows_checked"], 0)
        with self.assertRaises(ValueError):
            slr.audit_rows_against_sealed_registry(["not_a_dict"], repo_root=REPO_ROOT)  # type: ignore[list-item]
        with tempfile.TemporaryDirectory() as td_mal:
            bad_jsonl = Path(td_mal) / "corrupt.jsonl"
            bad_jsonl.write_text("{not valid json\n", encoding="utf-8")
            with self.assertRaises(ValueError):
                slr.load_canonical_sealed_registry(REPO_ROOT, extra_paths=(bad_jsonl,))
            bad_nonobj = Path(td_mal) / "nonobj.jsonl"
            bad_nonobj.write_text('["array_not_object"]\n', encoding="utf-8")
            with self.assertRaises(ValueError):
                slr.load_canonical_sealed_registry(REPO_ROOT, extra_paths=(bad_nonobj,))
            broken_mod = Path(td_mal) / "broken_mod.py"
            broken_mod.write_text("raise RuntimeError('boom')\n", encoding="utf-8")
            with self.assertRaises(RuntimeError):
                slr._load_module("_test_broken", broken_mod, required=True)
            with self.assertRaises(FileNotFoundError):
                slr._load_module("_test_missing", Path(td_mal) / "absent.py", required=True)

        # 6. P3: `require_exact=True` fails closed on missing tokenizer path
        with self.assertRaises(RuntimeError):
            v8c.resolve_functiongemma_tokenizer(
                tokenizer_json_path=Path("/nonexistent/functiongemma/tokenizer.json"),
                require_exact=True,
            )


if __name__ == "__main__":
    unittest.main()
