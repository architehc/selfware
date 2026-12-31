import importlib.util
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]
SCRIPT_PATH = REPO_ROOT / "scripts" / "long_horizon_bench.py"

spec = importlib.util.spec_from_file_location("long_horizon_bench", SCRIPT_PATH)
assert spec is not None and spec.loader is not None
lhb = importlib.util.module_from_spec(spec)
spec.loader.exec_module(lhb)


class LongHorizonBenchHarnessTests(unittest.TestCase):
    def test_v3_regression_output_contract_strict_exact_bytes_vs_normalized_display(self) -> None:
        # Item 1 (preserve v3 fixes + edge cases): exact_bytes_match is STRICT raw UTF-8 byte equality.
        identical = lhb.evaluate_output_contract("SELFWARE_BENCH_OK", "SELFWARE_BENCH_OK")
        self.assertTrue(identical["exact_bytes_match"])
        self.assertTrue(identical["normalized_display_match"])
        self.assertIsNone(identical["prohibited_framing"])

        for nl_variant in ("SELFWARE_BENCH_OK\n", "SELFWARE_BENCH_OK\r\n", "  SELFWARE_BENCH_OK  "):
            res = lhb.evaluate_output_contract(nl_variant, "SELFWARE_BENCH_OK")
            self.assertFalse(res["exact_bytes_match"], repr(nl_variant))
            self.assertTrue(res["normalized_display_match"], repr(nl_variant))
            self.assertIsNone(res["prohibited_framing"], repr(nl_variant))

        # Every earlier prohibited framing edge case must fail both exact_bytes and normalized_display:
        for framed, expected_tag in (
            ("", "empty_response"),
            ("   \n  ", "empty_response"),
            ("```\nSELFWARE_BENCH_OK\n```", "markdown_code_fence"),
            ("~~~\nSELFWARE_BENCH_OK\n~~~", "markdown_code_fence"),
            ("<tool_call>SELFWARE_BENCH_OK", "tool_call_markup"),
            ("<start_function_call>call:file_read{}", "tool_call_markup"),
            ("<|content_invoke_tool_json|>{}", "tool_call_markup"),
            ("deep-read-only-fixture.txt exact contents:\n\nSELFWARE_BENCH_OK", "file_or_label_header"),
            ("Answer:\nSELFWARE_BENCH_OK", "file_or_label_header"),
            ("Here is the exact output: SELFWARE_BENCH_OK", "explanatory_prose_prefix"),
            ("Based on voucher.txt: SELFWARE_BENCH_OK", "explanatory_prose_prefix"),
        ):
            res = lhb.evaluate_output_contract(framed, "SELFWARE_BENCH_OK")
            self.assertFalse(res["exact_bytes_match"], framed)
            self.assertFalse(res["normalized_display_match"], framed)
            self.assertEqual(res["prohibited_framing"], expected_tag, framed)

    def test_item2_release_matrix_restores_slq_and_windows_cpu_cuda_honestly(self) -> None:
        matrix = lhb.build_release_matrix_manifest()
        self.assertTrue(matrix["includes_slq"])
        self.assertTrue(matrix["includes_windows_cpu"])
        self.assertTrue(matrix["includes_windows_cuda"])
        self.assertEqual(
            matrix["model_order"],
            ["functiongemma", "lfm3", "slq", "lfm3-looped", "bonsai", "inkling"],
        )
        self.assertIn("windows-x86_64-cpu", matrix["lane_ids"])
        self.assertIn("windows-x86_64-cuda", matrix["lane_ids"])
        self.assertEqual(matrix["total_required_cells"], 36)
        self.assertFalse(matrix["release_matrix_complete"])

        slq_win_cuda = next(
            c for c in matrix["cells"] if c["cell_id"] == "windows-x86_64-cuda::slq"
        )
        self.assertEqual(slq_win_cuda["model_file"], "LFM3-1.7B-GSQ-Q6_K_SLQ.gguf")
        self.assertEqual(
            slq_win_cuda["expected_gguf_sha256"],
            "9541a534e5b88e0b9bd180b885b16bb1fd3e252e40a0c6aef95f858c1b2e9506",
        )
        self.assertEqual(slq_win_cuda["expected_compute_backend"], "nvidia-cuda")
        self.assertEqual(slq_win_cuda["expected_cuda_device_ordinal"], 0)
        self.assertEqual(slq_win_cuda["status"], "pending_target_host")
        self.assertFalse(slq_win_cuda["passed"])

        self.assertEqual(lhb.main(["--verify-release-matrix"]), 0)

    def test_varied_cycles_stratified_long_context_and_all_four_multifile_variants(self) -> None:
        c0 = lhb.generate_varied_direct_cases(0)
        c1 = lhb.generate_varied_direct_cases(1)
        self.assertNotEqual(c0[1]["expected_exact"], c1[1]["expected_exact"])
        self.assertNotEqual(c0[2]["expected_exact"], c1[2]["expected_exact"])

        lc = lhb.generate_stratified_long_context_cases()
        self.assertEqual(len(lc), 9)
        strata = {(c["stratum"]["rows"], c["stratum"]["depth"]) for c in lc}
        self.assertEqual(len(strata), 9)

        # Item 3: Verify all 4 varied multi-file edit packages fail holdout before fix and pass after fix!
        expected_variants = []
        for cycle_idx in range(4):
            with tempfile.TemporaryDirectory() as ws_tmp, tempfile.TemporaryDirectory() as ho_tmp:
                ws = Path(ws_tmp)
                ho = Path(ho_tmp)
                fx = lhb.build_varied_multifile_edit_fixture(cycle_idx, ws, ho)
                expected_variants.append(fx["variant"])
                pre = subprocess.run(
                    [sys.executable, fx["oracle_script"]],
                    capture_output=True,
                    text=True,
                )
                self.assertNotEqual(pre.returncode, 0, fx["variant"])

                if fx["variant"] == "billing_2file":
                    (ws / "billing" / "discount.py").write_text(
                        "def discount_basis_points() -> int:\n    return 500\n",
                        encoding="utf-8",
                    )
                    (ws / "billing" / "checkout.py").write_text(
                        "from .discount import discount_basis_points\n"
                        "def final_total_cents(subtotal_cents: int, tax_cents: int) -> int:\n"
                        "    bps = discount_basis_points()\n"
                        "    discounted = subtotal_cents - (subtotal_cents * bps) // 10_000\n"
                        "    return discounted + tax_cents\n",
                        encoding="utf-8",
                    )
                elif fx["variant"] == "inventory_3file":
                    (ws / "inventory" / "policy.py").write_text(
                        "def safety_stock_floor() -> int:\n    return 20\n",
                        encoding="utf-8",
                    )
                    (ws / "inventory" / "ledger.py").write_text(
                        "def available_units(on_hand: int, reserved: int) -> int:\n    return on_hand - reserved\n",
                        encoding="utf-8",
                    )
                elif fx["variant"] == "telemetry_2file":
                    (ws / "telemetry" / "units.py").write_text(
                        "def seconds_to_ms(sec: int) -> int:\n    return sec * 1000\n",
                        encoding="utf-8",
                    )
                    (ws / "telemetry" / "summary.py").write_text(
                        "from .units import seconds_to_ms\n"
                        "def total_within_sla_ms(samples_ms: list[int], sla_seconds: int) -> int:\n"
                        "    limit = seconds_to_ms(sla_seconds)\n"
                        "    return sum(x for x in samples_ms if x <= limit)\n",
                        encoding="utf-8",
                    )
                elif fx["variant"] == "scheduler_2file":
                    (ws / "scheduler" / "limits.py").write_text(
                        "def max_backoff_ms() -> int:\n    return 11000\n",
                        encoding="utf-8",
                    )
                    (ws / "scheduler" / "retry.py").write_text(
                        "from .limits import max_backoff_ms\n"
                        "def next_delay_ms(base_ms: int, attempt: int) -> int:\n"
                        "    raw = base_ms * (2 ** attempt)\n"
                        "    return min(raw, max_backoff_ms())\n",
                        encoding="utf-8",
                    )
                post = subprocess.run(
                    [sys.executable, fx["oracle_script"]],
                    capture_output=True,
                    text=True,
                )
                self.assertEqual(post.returncode, 0, f"{fx['variant']}: {post.stderr}")

        self.assertEqual(
            expected_variants,
            ["billing_2file", "inventory_3file", "telemetry_2file", "scheduler_2file"],
        )

    def test_v3_regression_strict_json_shape_and_item4_failed_response_preservation(self) -> None:
        # Item 1 (v3 Item 7) + Item 4 (preserve direct-response text & transport logs on failure):
        flat_case = lhb.generate_varied_direct_cases(0)[3]
        nested_case = lhb.generate_stratified_schema_cases(0)[0]
        valid_attr = {
            "gguf_sha256": "deadbeef" * 8,
            "compute_backend": "apple-metal",
            "cuda_device_ordinal": None,
        }

        r_clean = lhb.classify_direct_receipt(
            case=flat_case,
            resp={
                "choices": [{"message": {"content": json.dumps(flat_case["expected_json"])}}],
                "execution_attribution": valid_attr,
            },
            elapsed_ms=5.0,
            expected_gguf_sha256="deadbeef" * 8,
            expected_compute_backend="apple-metal",
            expected_cuda_device_ordinal=None,
        )
        self.assertTrue(r_clean["passed"], r_clean)
        self.assertNotIn("failure_diagnostics", r_clean)

        with tempfile.TemporaryDirectory() as ev_tmp:
            ev_dir = Path(ev_tmp)
            extra_nested = json.loads(json.dumps(nested_case["expected_json"]))
            extra_nested["endpoint"]["extra_port_field"] = 9999
            bad_json_str = json.dumps(extra_nested)
            r_extra = lhb.classify_direct_receipt(
                case=nested_case,
                resp={
                    "choices": [
                        {
                            "message": {
                                "content": bad_json_str,
                                "reasoning_content": "thought trace",
                            },
                            "finish_reason": "stop",
                        }
                    ],
                    "execution_attribution": valid_attr,
                    "_transport_log": "POST /v1/chat/completions -> HTTP 200 (112 bytes)",
                },
                elapsed_ms=5.0,
                expected_gguf_sha256="deadbeef" * 8,
                expected_compute_backend="apple-metal",
                expected_cuda_device_ordinal=None,
                evidence_dir=ev_dir,
            )
            self.assertFalse(r_extra["passed"])
            self.assertIn("extra JSON property", r_extra.get("schema_error", ""))
            # Item 4: Exact direct-response text, reasoning_content, and transport log MUST be preserved!
            diag = r_extra["failure_diagnostics"]
            self.assertEqual(diag["direct_response_text"], bad_json_str)
            self.assertEqual(diag["reasoning_content"], "thought trace")
            self.assertIn("HTTP 200", diag["transport_log"])
            self.assertTrue((ev_dir / "failed_cases" / f"{nested_case['id']}.json").is_file())
            self.assertTrue((ev_dir / "failed_cases" / f"{nested_case['id']}.transport.log").is_file())

            # Bool-as-integer rejection (`isinstance(True, int)` edge case in Python):
            bool_as_int = dict(flat_case["expected_json"])
            bool_as_int["temperature"] = True
            r_bool = lhb.classify_direct_receipt(
                case=flat_case,
                resp={
                    "choices": [{"message": {"content": json.dumps(bool_as_int)}}],
                    "execution_attribution": valid_attr,
                },
                elapsed_ms=5.0,
                expected_gguf_sha256="deadbeef" * 8,
                expected_compute_backend="apple-metal",
                expected_cuda_device_ordinal=None,
            )
            self.assertFalse(r_bool["passed"])
            self.assertIn("expected integer", r_bool.get("schema_error", ""))

            # HTTP 422 preserving server-side `error.raw_response_text` + attribution:
            r_422 = lhb.classify_direct_receipt(
                case=nested_case,
                resp={
                    "_http_error": True,
                    "http_status": 422,
                    "error_body": {
                        "error": {
                            "code": "structured_json_schema_violation",
                            "raw_response_text": "not valid json from model",
                            "reasoning_content": "model reasoning",
                        },
                        "execution_attribution": valid_attr,
                    },
                    "transport_log": "POST /v1/chat/completions -> HTTP 422",
                },
                elapsed_ms=12.5,
                expected_gguf_sha256="deadbeef" * 8,
                expected_compute_backend="apple-metal",
                expected_cuda_device_ordinal=None,
                evidence_dir=ev_dir,
            )
            self.assertFalse(r_422["passed"])
            self.assertTrue(r_422["attribution_verified"])
            self.assertEqual(
                r_422["failure_diagnostics"]["direct_response_text"],
                "not valid json from model",
            )
            self.assertEqual(
                r_422["failure_diagnostics"]["reasoning_content"],
                "model reasoning",
            )

    def test_item5_trusted_single_use_host_approvals_reject_self_consistent_digests_and_replay(self) -> None:
        expected_sha = "11" * 32
        fallback_sha = "22" * 32

        # 1. Forged self-consistent v3 digest WITHOUT a trusted host approval artifact MUST be rejected!
        forged_digest = lhb.compute_operator_consent_digest(
            previous_model="Ternary-Bonsai-2.5-27B",
            previous_endpoint="http://127.0.0.1:9001/v1",
            new_model="functiongemma-270m-it",
            new_gguf_sha256=fallback_sha,
            new_endpoint="http://127.0.0.1:9002/v1",
            reason="operator_approved_recovery",
        )
        forged_stdout = json.dumps(
            {
                "session_id": "sess-001",
                "exit_status": 0,
                "requested_model": "Ternary-Bonsai-2.5-27B",
                "actual_model": "functiongemma-270m-it",
                "requested_model_turns_completed": 1,
                "backend_changes": [
                    {
                        "previous_model": "Ternary-Bonsai-2.5-27B",
                        "previous_endpoint": "http://127.0.0.1:9001/v1",
                        "new_model": "functiongemma-270m-it",
                        "new_gguf_sha256": fallback_sha,
                        "new_endpoint": "http://127.0.0.1:9002/v1",
                        "reason": "operator_approved_recovery",
                        "operator_approved": True,
                        "approval_consent_sha256": forged_digest,
                    }
                ],
            }
        )
        with tempfile.TemporaryDirectory() as host_tmp:
            host_dir = Path(host_tmp) / "approvals"
            reg = lhb.HostFallbackApprovalRegistry(host_dir)

            r_forged = lhb.classify_agent_receipt(
                requested_model="Ternary-Bonsai-2.5-27B",
                expected_gguf_sha256=expected_sha,
                compute_backend="nvidia-cuda",
                cuda_device_ordinal=0,
                process_exit_code=0,
                timed_out=False,
                raw_stdout=forged_stdout,
                host_approval_dir=host_dir,
            )
            self.assertEqual(r_forged["fallback_classification"], "unapproved_fallback")
            self.assertEqual(r_forged["task_outcome"], "failed_model_substitution")

            # 2. Issue a real host approval artifact; BEFORE consumption, pending artifact MUST NOT pass!
            issued = reg.issue_single_use_approval(
                session_id="sess-002",
                previous_model="Ternary-Bonsai-2.5-27B",
                previous_endpoint="http://user:secret@127.0.0.1:9001/v1",
                new_model="functiongemma-270m-it",
                new_gguf_sha256=fallback_sha,
                new_endpoint="http://127.0.0.1:9002/v1",
                reason="operator_approved_recovery",
            )
            pending_stdout = json.dumps(
                {
                    "session_id": "sess-002",
                    "exit_status": 0,
                    "requested_model": "Ternary-Bonsai-2.5-27B",
                    "actual_model": "functiongemma-270m-it",
                    "requested_model_turns_completed": 1,
                    "backend_changes": [
                        {
                            "previous_model": "Ternary-Bonsai-2.5-27B",
                            "previous_endpoint": "http://127.0.0.1:9001/v1",
                            "new_model": "functiongemma-270m-it",
                            "new_gguf_sha256": fallback_sha,
                            "new_endpoint": "http://127.0.0.1:9002/v1",
                            "reason": "operator_approved_recovery",
                            "operator_approved": True,
                            "approval_artifact_id": issued["approval_id"],
                            "approval_hmac_sha256": issued["host_hmac_sha256"],
                        }
                    ],
                }
            )
            r_unconsumed = lhb.classify_agent_receipt(
                requested_model="Ternary-Bonsai-2.5-27B",
                expected_gguf_sha256=expected_sha,
                compute_backend="nvidia-cuda",
                cuda_device_ordinal=0,
                process_exit_code=0,
                timed_out=False,
                raw_stdout=pending_stdout,
                host_approval_dir=host_dir,
            )
            self.assertEqual(r_unconsumed["fallback_classification"], "unapproved_fallback")

            # 3. Consume single-use approval atomically; second consume attempt MUST raise!
            consumed = reg.consume_single_use_approval(
                approval_id=issued["approval_id"],
                session_id="sess-002",
                previous_model="Ternary-Bonsai-2.5-27B",
                previous_endpoint="http://127.0.0.1:9001/v1",
                new_model="functiongemma-270m-it",
                new_gguf_sha256=fallback_sha,
                new_endpoint="http://127.0.0.1:9002/v1",
                reason="operator_approved_recovery",
            )
            self.assertIsNotNone(consumed.get("consumed_at_unix_ms"))
            with self.assertRaises(Exception):
                reg.consume_single_use_approval(
                    approval_id=issued["approval_id"],
                    session_id="sess-002",
                    previous_model="Ternary-Bonsai-2.5-27B",
                    previous_endpoint="http://127.0.0.1:9001/v1",
                    new_model="functiongemma-270m-it",
                    new_gguf_sha256=fallback_sha,
                    new_endpoint="http://127.0.0.1:9002/v1",
                    reason="operator_approved_recovery",
                )

            # 4. First verification passes as `approved_digest_bound_fallback`, and REPLAY fails!
            seen_ids: set[str] = set()
            r_approved = lhb.classify_agent_receipt(
                requested_model="Ternary-Bonsai-2.5-27B",
                expected_gguf_sha256=expected_sha,
                compute_backend="nvidia-cuda",
                cuda_device_ordinal=0,
                process_exit_code=0,
                timed_out=False,
                raw_stdout=pending_stdout,
                host_approval_dir=host_dir,
                seen_approval_ids=seen_ids,
            )
            self.assertEqual(r_approved["fallback_classification"], "approved_digest_bound_fallback")
            self.assertEqual(r_approved["eval_validity"], "contaminated_by_approved_fallback")
            self.assertEqual(r_approved["task_outcome"], "approved_fallback_not_primary_eval")

            r_replay = lhb.classify_agent_receipt(
                requested_model="Ternary-Bonsai-2.5-27B",
                expected_gguf_sha256=expected_sha,
                compute_backend="nvidia-cuda",
                cuda_device_ordinal=0,
                process_exit_code=0,
                timed_out=False,
                raw_stdout=pending_stdout,
                host_approval_dir=host_dir,
                seen_approval_ids=seen_ids,
            )
            self.assertEqual(r_replay["fallback_classification"], "unapproved_fallback")
            self.assertEqual(r_replay["task_outcome"], "failed_model_substitution")

            # 5. Zero original turns MUST still be rejected unconditionally even with consumed host approval!
            zero_obj = json.loads(pending_stdout)
            zero_obj["requested_model_turns_completed"] = 0
            r_zero = lhb.classify_agent_receipt(
                requested_model="Ternary-Bonsai-2.5-27B",
                expected_gguf_sha256=expected_sha,
                compute_backend="nvidia-cuda",
                cuda_device_ordinal=0,
                process_exit_code=0,
                timed_out=False,
                raw_stdout=json.dumps(zero_obj),
                host_approval_dir=host_dir,
            )
            self.assertEqual(r_zero["eval_validity"], "integration_aborted_not_model_eval")
            self.assertEqual(r_zero["task_outcome"], "integration_aborted_not_model_eval")

    def test_item7_and_item8_functiongemma_refusal_and_bonsai_inkling_timeout_forensics(self) -> None:
        # Item 7: FunctionGemma multi-file refusal routes to `lfm3` and is classified cleanly (not passed, not crash).
        fg_stdout = json.dumps(
            {
                "session_id": "fg-refuse-1",
                "exit_status": 1,
                "model": "Functiongemma-270M-It",
                "requested_model": "Functiongemma-270M-It",
                "actual_model": "Functiongemma-270M-It",
                "requested_model_turns_completed": 0,
                "stop_reason": "error: UnsupportedCapability: FunctionGemma-270M refuses multi-file edits. Route coding tasks to LFM3: run `selfware guide --use lfm3`.",
                "capability_refusal": {
                    "refused": True,
                    "recommended_model": "lfm3",
                },
            }
        )
        r_fg = lhb.classify_agent_receipt(
            requested_model="Functiongemma-270M-It",
            expected_gguf_sha256="90" * 32,
            compute_backend="apple-metal",
            cuda_device_ordinal=None,
            process_exit_code=1,
            timed_out=False,
            raw_stdout=fg_stdout,
            holdout_passed=False,
        )
        self.assertEqual(r_fg["task_outcome"], "capability_refusal_routed_to_lfm3")
        self.assertTrue(r_fg["capability_refusal"]["routed_to_lfm3"])
        self.assertEqual(r_fg["model_quality_label"], "tier_scoped_capability_refusal")

        # Item 8a: Bonsai/Inkling wall-clock timeout AFTER persisted checkpoint + holdout pass ->
        # recovers checkpoint turns & attribution and assigns `wall_budget_exhausted_after_verified_edits`
        # instead of mislabeling as a 0-turn abort or model logic failure!
        bonsai_sha = "92" * 32
        with tempfile.TemporaryDirectory() as tmp:
            home = Path(tmp) / "home"
            ws = Path(tmp) / "ws"
            cp_dir = home / ".selfware" / "checkpoints" / "bonsai-ep2"
            mr_dir = ws / ".selfware" / "mutation_receipts"
            cp_dir.mkdir(parents=True)
            mr_dir.mkdir(parents=True)
            (cp_dir / "checkpoint.json").write_text(
                json.dumps(
                    {
                        "task_id": "bonsai-ep2",
                        "status": "InProgress",
                        "iteration": 5,
                        "tool_calls": [
                            {"tool_name": "file_edit", "success": True},
                            {"tool_name": "file_edit", "success": True},
                            {"tool_name": "file_read", "success": True},
                        ],
                        "turn_attributions": [
                            {
                                "gguf_sha256": bonsai_sha,
                                "compute_backend": "apple-metal",
                                "cuda_device_ordinal": None,
                            }
                        ],
                        "reconciled_mutations": [{"path": "billing/discount.py", "readback_verified": True}],
                    }
                ),
                encoding="utf-8",
            )
            forensics = lhb.inspect_timeout_checkpoints_and_receipts(home, ws)
            self.assertTrue(forensics["checkpoint_found"])
            self.assertEqual(forensics["mutating_tool_calls_completed"], 2)

            r_bonsai_to = lhb.classify_agent_receipt(
                requested_model="Ternary-Bonsai-2.5-27B",
                expected_gguf_sha256=bonsai_sha,
                compute_backend="apple-metal",
                cuda_device_ordinal=None,
                process_exit_code=None,
                timed_out=True,
                raw_stdout="",
                raw_stderr="wall timeout reached during done_check",
                holdout_passed=True,
                checkpoint_forensics=forensics,
                process_tree_cleanup={"clean": True, "surviving_descendant_pids": []},
            )
            self.assertEqual(r_bonsai_to["task_outcome"], "partial_reconciled_timeout")
            self.assertTrue(r_bonsai_to["attribution_verified"])
            self.assertEqual(
                r_bonsai_to["model_quality_label"],
                "wall_budget_exhausted_after_verified_edits",
            )
            self.assertIn("wall timeout reached", r_bonsai_to["failure_logs"]["controller_stderr_log"])

            # Item 8b: Unclean process tree MUST block assigning any model-quality pass/fail label!
            r_unclean = lhb.classify_agent_receipt(
                requested_model="Inkling 2 Mini GSQ-RCO",
                expected_gguf_sha256=bonsai_sha,
                compute_backend="apple-metal",
                cuda_device_ordinal=None,
                process_exit_code=0,
                timed_out=False,
                raw_stdout=json.dumps(
                    {
                        "exit_status": 0,
                        "requested_model": "Inkling 2 Mini GSQ-RCO",
                        "actual_model": "Inkling 2 Mini GSQ-RCO",
                        "requested_model_turns_completed": 1,
                        "turn_attributions": [
                            {
                                "gguf_sha256": bonsai_sha,
                                "compute_backend": "apple-metal",
                                "cuda_device_ordinal": None,
                            }
                        ],
                        "answer": "OK",
                    }
                ),
                expected_exact="OK",
                process_tree_cleanup={"clean": False, "surviving_descendant_pids": [99999]},
            )
            self.assertEqual(r_unclean["task_outcome"], "failed_unclean_process_tree")
            self.assertEqual(r_unclean["eval_validity"], "contaminated_by_unclean_process_tree")
            self.assertEqual(r_unclean["model_quality_label"], "unassigned_unclean_process_tree")

    def test_overall_exit_decision_requires_final_recall_exact_long_context_clean_trees_and_agents(self) -> None:
        base_report = {
            "direct_cases": [{"passed": True}],
            "long_context_cases": [{"passed": True}],
            "agent_episodes": [{"passed": True, "process_tree_cleanup": {"clean": True}}],
            "appended_turn_cache": {
                "cache_reuse_verified": True,
                "final_recall_exact": True,
                "all_turns_attributed": True,
            },
        }
        self.assertTrue(lhb.evaluate_suite_overall_pass(base_report))

        for mutator in (
            lambda r: r["appended_turn_cache"].__setitem__("final_recall_exact", False),
            lambda r: r.__setitem__("long_context_cases", []),
            lambda r: r["agent_episodes"][0].__setitem__("passed", False),
            lambda r: r["agent_episodes"][0]["process_tree_cleanup"].__setitem__("clean", False),
        ):
            clone = json.loads(json.dumps(base_report))
            mutator(clone)
            self.assertFalse(lhb.evaluate_suite_overall_pass(clone))

    def test_github_workflow_inline_python_snippets_parse_without_indentation_errors(self) -> None:
        import ast
        import re

        wf_dir = REPO_ROOT / ".github" / "workflows"
        checked = 0
        for yml in sorted(wf_dir.glob("*.yml")):
            lines = yml.read_text(encoding="utf-8").splitlines()
            i = 0
            while i < len(lines):
                m_run = re.match(r"^(\s*)run:\s*\|[-+]?\s*$", lines[i])
                if not m_run:
                    i += 1
                    continue
                key_indent = len(m_run.group(1))
                i += 1
                block_lines: list[str] = []
                base_indent = None
                while i < len(lines):
                    raw = lines[i]
                    if raw.strip() == "":
                        block_lines.append("")
                        i += 1
                        continue
                    cur_indent = len(raw) - len(raw.lstrip(" "))
                    if cur_indent <= key_indent:
                        break
                    if base_indent is None:
                        base_indent = cur_indent
                    block_lines.append(raw[base_indent:] if len(raw) >= base_indent else "")
                    i += 1
                script = "\n".join(block_lines)
                for m_c in re.finditer(r"python3?\s+-c\s+'([^']+)'", script, re.DOTALL):
                    code = re.sub(r"\$\{\{[^}]+\}\}", "0", m_c.group(1))
                    ast.parse(code, filename=f"{yml.name}:python-c")
                    checked += 1
                for m_hd in re.finditer(
                    r"python3?[^\n]*<<'?(PY|PYTHON)'?\n(.*?)\n\1(?:\n|$)",
                    script,
                    re.DOTALL,
                ):
                    code = re.sub(r"\$\{\{[^}]+\}\}", "0", m_hd.group(2))
                    ast.parse(code, filename=f"{yml.name}:heredoc")
                    checked += 1
        self.assertGreaterEqual(checked, 8)

    def test_macos26_concurrency_slot_in_workflows(self) -> None:
        ci_text = (REPO_ROOT / ".github" / "workflows" / "ci.yml").read_text(encoding="utf-8")
        mob_text = (REPO_ROOT / ".github" / "workflows" / "mobile-ci.yml").read_text(encoding="utf-8")
        expected_slot = "group: macos26-slot-${{ github.ref }}-${{ github.sha }}"
        self.assertIn(expected_slot, ci_text)
        self.assertIn(expected_slot, mob_text)

    def test_p1_four_level_capacity_evidence_never_promotes_geometry_or_allocation_to_quality_validated(self) -> None:
        events = [
            # Passing needle probe at 5146 prompt tokens on lfm3/cuda/q8_0 (ctx 32768)
            {
                "slug": "lfm3",
                "device": "cuda",
                "kv": "q8_0",
                "context": 32768,
                "name": "long_context_300_rows",
                "measurement": True,
                "passed": True,
                "usage": {"prompt_tokens": 5146},
                "timings": {"kv_allocated_bytes": 38_377_881},
            },
            # Failing deeper probe at 16384 prompt tokens on lfm3/cuda/q8_0 -> exercised=16384, quality_validated stays 5146!
            {
                "slug": "lfm3",
                "device": "cuda",
                "kv": "q8_0",
                "context": 32768,
                "name": "depth_16384_position_0.5",
                "measurement": "context_depth",
                "passed": False,
                "usage": {"prompt_tokens": 16384},
            },
            # Performance-only streaming probe at 9000 prompt tokens -> MUST NOT count as quality_validated!
            {
                "slug": "lfm3",
                "device": "cuda",
                "kv": "q8_0",
                "context": 32768,
                "name": "decode_64_stream",
                "category": "streaming_decode_probe",
                "measurement": "performance",
                "passed": True,
                "usage": {"prompt_tokens": 9000},
            },
            # Lazy-allocated 32768 server on functiongemma/cuda/turboquant with only a failing 14-token probe
            {
                "slug": "functiongemma",
                "device": "cuda",
                "kv": "turboquant",
                "context": 32768,
                "name": "allocation_exact",
                "measurement": "context_allocation",
                "passed": False,
                "usage": {"prompt_tokens": 14},
            },
        ]
        report = lhb.build_four_level_capacity_report(events=events)
        self.assertEqual(
            tuple(report["kv_modes"]),
            ("f32", "f16", "q8_0", "gsq", "q4_rot", "q4k2v", "turboquant", "q2_rot"),
        )
        self.assertEqual(report["reserves"]["ram_reserve_bytes"], 8 * 1024 ** 3)
        self.assertEqual(report["reserves"]["vram_reserve_bytes"], 2 * 1024 ** 3)
        self.assertEqual(report["total_cells"], 6 * 2 * 8)

        lfm3_q8 = report["by_key"]["lfm3|cuda|q8_0"]
        self.assertEqual(lfm3_q8["geometry_fit"], 262144)
        self.assertEqual(lfm3_q8["server_allocated"], 32768)
        self.assertTrue(lfm3_q8["lazy_kv_paging"])
        self.assertFalse(lfm3_q8["levels"]["server_allocated"]["implies_full_context_quality"])
        self.assertEqual(lfm3_q8["prompt_exercised"], 16384)
        self.assertEqual(lfm3_q8["quality_validated"], 5146)
        self.assertEqual(lfm3_q8["highest_evidence_level"], "quality_validated")
        self.assertEqual(lfm3_q8["quality_validation_scope"], "external_oracle_passed")

        fg_tq = report["by_key"]["functiongemma|cuda|turboquant"]
        self.assertEqual(fg_tq["geometry_fit"], 32768)
        self.assertEqual(fg_tq["server_allocated"], 32768)
        self.assertTrue(fg_tq["lazy_kv_paging"])
        self.assertEqual(fg_tq["prompt_exercised"], 14)
        self.assertEqual(fg_tq["quality_validated"], 0)
        self.assertEqual(fg_tq["quality_validation_scope"], "none")
        self.assertNotEqual(fg_tq["highest_evidence_level"], "quality_validated")

        # Unrun KV modes never inherit geometry_fit or server_allocated into quality_validated
        fg_f32 = report["by_key"]["functiongemma|cpu|f32"]
        self.assertEqual(fg_f32["geometry_fit"], 32768)
        self.assertEqual(fg_f32["server_allocated"], 0)
        self.assertEqual(fg_f32["prompt_exercised"], 0)
        self.assertEqual(fg_f32["quality_validated"], 0)

        # Custom VRAM reserve shrinks geometry_fit deterministically on constrained GPUs
        tight = lhb.build_four_level_capacity_report(
            models=[
                {
                    "slug": "custom7b",
                    "native_context": 131072,
                    "num_kv_layers": 32,
                    "num_kv_heads": 8,
                    "head_dim": 128,
                    "fixed_ram_bytes": 4 * 1024 ** 3,
                    "fixed_vram_bytes": 4 * 1024 ** 3,
                }
            ],
            events=[],
            total_vram_bytes=8 * 1024 ** 3,
            vram_reserve_bytes=2 * 1024 ** 3,
        )
        # 2 GiB left for KV at f16 (131072 B/tok) -> 16384 tokens (< 131072 native), quality_validated == 0
        c_f16 = tight["by_key"]["custom7b|cuda|f16"]
        self.assertEqual(c_f16["geometry_fit"], 16384)
        self.assertEqual(c_f16["quality_validated"], 0)

    def test_p1_cache_telemetry_on_all_turn_types_and_bonsai_zero_reuse_cache_guard(self) -> None:
        # 1. Exact Bonsai 150011ms -> 19641ms timeout pair with 0 reused tokens MUST NOT be a 7.64x cache win!
        bonsai_first = {
            "elapsed_ms": 150011.0,
            "passed": False,
            "usage": {"prompt_tokens": 5200, "prefix_cache_reused_tokens": 0},
        }
        bonsai_second = {
            "elapsed_ms": 19641.0,
            "passed": True,
            "usage": {
                "prompt_tokens": 5200,
                "prefix_cache_reused_tokens": 0,
                "prefix_cache_eviction_reason": "slot_reset_after_client_timeout",
            },
        }
        guard_timeout = lhb.evaluate_prefix_cache_pair(bonsai_first, bonsai_second, True)
        self.assertFalse(guard_timeout["cache_win"])
        self.assertIsNone(guard_timeout["verified_cache_speedup_x"])
        self.assertEqual(guard_timeout["status"], "zero_reuse_not_a_cache_win")
        self.assertEqual(
            guard_timeout["prefix_cache_eviction_reason"], "slot_reset_after_client_timeout"
        )
        self.assertEqual(guard_timeout["second_evaluated_prompt_tokens"], 5200)

        # Even if both requests passed, 0 reused tokens MUST return zero_reuse_not_a_cache_win!
        bonsai_both_pass_zero_reuse = lhb.evaluate_prefix_cache_pair(
            {"elapsed_ms": 150011.0, "passed": True, "prefix_cache_reused_tokens": 0},
            {"elapsed_ms": 19641.0, "passed": True, "prefix_cache_reused_tokens": 0},
            True,
        )
        self.assertFalse(bonsai_both_pass_zero_reuse["cache_win"])
        self.assertIsNone(bonsai_both_pass_zero_reuse["verified_cache_speedup_x"])
        self.assertEqual(bonsai_both_pass_zero_reuse["status"], "zero_reuse_not_a_cache_win")

        # Prefix cache disabled -> never a cache win
        disabled_res = lhb.evaluate_prefix_cache_pair(
            {"elapsed_ms": 20000.0, "passed": True},
            {"elapsed_ms": 2000.0, "passed": True, "prefix_cache_reused_tokens": 4000},
            False,
        )
        self.assertFalse(disabled_res["cache_win"])
        self.assertIsNone(disabled_res["verified_cache_speedup_x"])

        # Reused > 0 but second case failed quality check -> never a cache win
        failed_second = lhb.evaluate_prefix_cache_pair(
            {"elapsed_ms": 61200.0, "passed": True},
            {"elapsed_ms": 3158.0, "passed": False, "prefix_cache_reused_tokens": 4733},
            True,
        )
        self.assertFalse(failed_second["cache_win"])
        self.assertIsNone(failed_second["verified_cache_speedup_x"])

        # Verified warm-cache hit (lfm3 cuda: 61200ms -> 3158ms, 4733 reused tokens, both passed)
        warm_win = lhb.evaluate_prefix_cache_pair(
            {"elapsed_ms": 61200.0, "passed": True, "usage": {"prompt_tokens": 4760, "prefix_cache_reused_tokens": 0}},
            {"elapsed_ms": 3158.0, "passed": True, "usage": {"prompt_tokens": 4760, "prefix_cache_reused_tokens": 4733}},
            True,
        )
        self.assertTrue(warm_win["cache_win"])
        self.assertAlmostEqual(warm_win["verified_cache_speedup_x"], 19.379, places=2)
        self.assertEqual(warm_win["first_evaluated_prompt_tokens"], 4760)
        self.assertEqual(warm_win["second_evaluated_prompt_tokens"], 27)

        # 2. Direct & Agent receipts record prefix_cache_reused_tokens, evaluated_prompt_tokens, prefix_cache_eviction_reason
        direct_case = lhb.generate_varied_direct_cases(0)[0]
        sha = "aa" * 32
        direct_rec = lhb.classify_direct_receipt(
            case=direct_case,
            resp={
                "choices": [{"message": {"content": direct_case["expected_exact"]}}],
                "usage": {
                    "prompt_tokens": 120,
                    "prefix_cache_reused_tokens": 90,
                    "prefix_cache_eviction_reason": "idle_ttl_expired",
                },
                "execution_attribution": {
                    "gguf_sha256": sha,
                    "compute_backend": "cpu-simd",
                    "cuda_device_ordinal": None,
                },
            },
            elapsed_ms=10.0,
            expected_gguf_sha256=sha,
            expected_compute_backend="cpu-simd",
            expected_cuda_device_ordinal=None,
        )
        self.assertTrue(direct_rec["passed"])
        self.assertEqual(direct_rec["prefix_cache_reused_tokens"], 90)
        self.assertEqual(direct_rec["evaluated_prompt_tokens"], 30)
        self.assertEqual(direct_rec["prefix_cache_eviction_reason"], "idle_ttl_expired")

        agent_rec = lhb.classify_agent_receipt(
            requested_model="lfm3",
            expected_gguf_sha256=sha,
            compute_backend="cpu-simd",
            cuda_device_ordinal=None,
            process_exit_code=0,
            timed_out=False,
            raw_stdout=json.dumps(
                {
                    "exit_status": 0,
                    "requested_model": "lfm3",
                    "actual_model": "LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf",
                    "requested_model_turns_completed": 2,
                    "answer": "OK",
                    "turn_attributions": [
                        {
                            "gguf_sha256": sha,
                            "compute_backend": "cpu-simd",
                            "cuda_device_ordinal": None,
                            "prompt_tokens": 400,
                            "prefix_cache_reused_tokens": 0,
                            "prefix_cache_eviction_reason": "cold_start",
                        },
                        {
                            "gguf_sha256": sha,
                            "compute_backend": "cpu-simd",
                            "cuda_device_ordinal": None,
                            "prompt_tokens": 550,
                            "prefix_cache_reused_tokens": 380,
                            "prefix_cache_eviction_reason": None,
                        },
                    ],
                }
            ),
            expected_exact="OK",
        )
        self.assertTrue(agent_rec["passed"])
        self.assertEqual(agent_rec["prefix_cache_reused_tokens"], 380)
        self.assertEqual(agent_rec["evaluated_prompt_tokens"], 570)
        self.assertEqual(agent_rec["prefix_cache_eviction_reason"], "cold_start")
        self.assertEqual(len(agent_rec["turn_cache_metrics"]), 2)
        self.assertEqual(agent_rec["turn_cache_metrics"][1]["evaluated_prompt_tokens"], 170)

    def test_p1_kv_mode_promotion_gate_enforces_quality_parity_and_speed_or_memory_gain(self) -> None:
        baseline_q8 = {
            "kv_mode": "q8_0",
            "retrieval_pass_rate": 100.0,
            "quality_pass_rate": 100.0,
            "decode_tok_s": 71.89,
            "kv_allocated_bytes": 38_377_881,
        }

        # Lower retrieval pass rate -> rejected even with 4x memory compression and higher tok/s
        bad_retrieval = lhb.evaluate_kv_mode_promotion(
            {
                "kv_mode": "q2_rot",
                "retrieval_pass_rate": 66.7,
                "quality_pass_rate": 100.0,
                "decode_tok_s": 95.0,
                "kv_allocated_bytes": 4_991_221,
            },
            baseline_q8,
        )
        self.assertFalse(bad_retrieval["promoted"])
        self.assertIn("retrieval_pass_rate", bad_retrieval["rejection_reason"])

        # Lower general quality pass rate -> rejected
        bad_quality = lhb.evaluate_kv_mode_promotion(
            {
                "kv_mode": "turboquant",
                "retrieval_pass_rate": 100.0,
                "quality_pass_rate": 66.7,
                "decode_tok_s": 88.0,
                "kv_allocated_bytes": 6_000_000,
            },
            baseline_q8,
        )
        self.assertFalse(bad_quality["promoted"])
        self.assertIn("quality_pass_rate", bad_quality["rejection_reason"])

        # Quality-equal, but slower AND larger (e.g. f16 vs q8_0) -> rejected
        no_gain = lhb.evaluate_kv_mode_promotion(
            {
                "kv_mode": "f16",
                "retrieval_pass_rate": 100.0,
                "quality_pass_rate": 100.0,
                "decode_tok_s": 68.0,
                "kv_allocated_bytes": 76_000_000,
            },
            baseline_q8,
        )
        self.assertFalse(no_gain["promoted"])
        self.assertIn("no_measured_speed_or_memory_advantage", no_gain["rejection_reason"])

        # Quality-equal + memory advantage (smaller KV allocation) -> promoted!
        mem_winner = lhb.evaluate_kv_mode_promotion(
            {
                "kv_mode": "gsq",
                "retrieval_pass_rate": 100.0,
                "quality_pass_rate": 100.0,
                "decode_tok_s": 71.89,
                "kv_allocated_bytes": 10_013_900,
            },
            baseline_q8,
        )
        self.assertTrue(mem_winner["promoted"])
        self.assertTrue(mem_winner["memory_advantage"])
        self.assertIsNone(mem_winner["rejection_reason"])

        # Quality-equal + speed advantage (faster decode tok/s) -> promoted!
        speed_winner = lhb.evaluate_kv_mode_promotion(
            {
                "kv_mode": "q4_rot",
                "retrieval_pass_rate": 100.0,
                "quality_pass_rate": 100.0,
                "decode_tok_s": 83.4,
                "kv_allocated_bytes": 38_377_881,
            },
            baseline_q8,
        )
        self.assertTrue(speed_winner["promoted"])
        self.assertTrue(speed_winner["speed_advantage"])
        self.assertIsNone(speed_winner["rejection_reason"])

        # Unmeasured 0 tok/s baseline -> rejected for both speed and memory challengers
        zero_base = {**baseline_q8, "decode_tok_s": 0.0}
        unmeasured_base_res = lhb.evaluate_kv_mode_promotion(
            {
                "kv_mode": "q4_rot",
                "retrieval_pass_rate": 100.0,
                "quality_pass_rate": 100.0,
                "decode_tok_s": 83.4,
                "kv_allocated_bytes": 10_013_900,
            },
            zero_base,
        )
        self.assertFalse(unmeasured_base_res["promoted"])
        self.assertFalse(unmeasured_base_res["speed_advantage"])
        self.assertIn("unmeasured_baseline_decode_tok_s", unmeasured_base_res["rejection_reason"])

    def test_p1_streaming_sse_http_helper_and_100_percent_final_chunk_attribution(self) -> None:
        import http.server
        import threading

        sha = "e6" * 32
        bound_model = "LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf"
        mode_box = {"mode": "valid_final_attr"}

        class SseHandler(http.server.BaseHTTPRequestHandler):
            def do_POST(self) -> None:  # noqa: N802
                _ = self.rfile.read(int(self.headers.get("Content-Length", "0")))
                self.send_response(200)
                self.send_header("Content-Type", "text/event-stream")
                self.end_headers()
                mode = mode_box["mode"]
                first_chunk = {
                    "id": "cmpl-1",
                    "object": "chat.completion.chunk",
                    "model": bound_model,
                    "choices": [{"index": 0, "delta": {"content": "1 2 3"}, "finish_reason": None}],
                }
                if mode == "early_only_no_final_attr":
                    first_chunk["execution_attribution"] = {
                        "gguf_sha256": sha,
                        "compute_backend": "nvidia-cuda",
                        "cuda_device_ordinal": 0,
                        "actual_model": bound_model,
                    }
                    final_chunk = {
                        "id": "cmpl-1",
                        "object": "chat.completion.chunk",
                        "model": bound_model,
                        "choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}],
                        "usage": {"prompt_tokens": 26, "completion_tokens": 3, "prefix_cache_reused_tokens": 12},
                    }
                elif mode == "wrong_model_in_final_attr":
                    final_chunk = {
                        "id": "cmpl-1",
                        "object": "chat.completion.chunk",
                        "model": "forged-other-model",
                        "choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}],
                        "usage": {"prompt_tokens": 26, "completion_tokens": 3, "prefix_cache_reused_stream": 0},
                        "execution_attribution": {
                            "gguf_sha256": sha,
                            "compute_backend": "nvidia-cuda",
                            "cuda_device_ordinal": 0,
                            "actual_model": "forged-other-model",
                        },
                    }
                else:
                    final_chunk = {
                        "id": "cmpl-1",
                        "object": "chat.completion.chunk",
                        "model": bound_model,
                        "choices": [{"index": 0, "delta": {"content": " 4 5"}, "finish_reason": "stop"}],
                        "usage": {
                            "prompt_tokens": 26,
                            "completion_tokens": 5,
                            "prefix_cache_reused_tokens": 10,
                        },
                        "execution_attribution": {
                            "gguf_sha256": sha,
                            "runtime_model_id": bound_model,
                            "compute_backend": "nvidia-cuda",
                            "cuda_device_ordinal": 0,
                        },
                    }
                payload = (
                    f"data: {json.dumps(first_chunk)}\n\n"
                    f"data: {json.dumps(final_chunk)}\n\n"
                    "data: [DONE]\n\n"
                ).encode("utf-8")
                self.wfile.write(payload)

            def log_message(self, fmt: str, *args: object) -> None:
                return

        srv = http.server.ThreadingHTTPServer(("127.0.0.1", 0), SseHandler)
        port = srv.server_address[1]
        t = threading.Thread(target=srv.serve_forever, daemon=True)
        t.start()
        try:
            url = f"http://127.0.0.1:{port}/v1/chat/completions"
            probe_case = lhb.build_decode_64_stream_case(0)
            self.assertEqual(probe_case["name"], "decode_64_stream")
            self.assertTrue(probe_case["payload"]["stream"])

            # 1. Valid final-SSE chunk attribution passes 100%
            sse_ok = lhb.http_post_sse_json(url, probe_case["payload"], timeout=10.0)
            rec_ok = lhb.classify_direct_receipt(
                case=probe_case,
                resp=sse_ok,
                elapsed_ms=15.0,
                expected_gguf_sha256=sha,
                expected_compute_backend="nvidia-cuda",
                expected_cuda_device_ordinal=0,
                expected_model=bound_model,
            )
            self.assertTrue(rec_ok["passed"], rec_ok)
            self.assertTrue(rec_ok["final_sse_attribution_verified"])
            self.assertEqual(rec_ok["prefix_cache_reused_tokens"], 10)
            self.assertEqual(rec_ok["evaluated_prompt_tokens"], 16)
            self.assertIsNotNone(rec_ok.get("ttft_ms"))

            # 2. Attribution present only on early chunk and missing on final SSE chunk MUST fail!
            mode_box["mode"] = "early_only_no_final_attr"
            sse_missing_final = lhb.http_post_sse_json(url, probe_case["payload"], timeout=10.0)
            rec_missing = lhb.classify_direct_receipt(
                case=probe_case,
                resp=sse_missing_final,
                elapsed_ms=15.0,
                expected_gguf_sha256=sha,
                expected_compute_backend="nvidia-cuda",
                expected_cuda_device_ordinal=0,
                expected_model=bound_model,
            )
            self.assertFalse(rec_missing["passed"])
            self.assertFalse(rec_missing["final_sse_attribution_verified"])

            # 3. Mismatched actual_model in final SSE chunk MUST fail!
            mode_box["mode"] = "wrong_model_in_final_attr"
            sse_wrong_model = lhb.http_post_sse_json(url, probe_case["payload"], timeout=10.0)
            rec_wrong_model = lhb.classify_direct_receipt(
                case=probe_case,
                resp=sse_wrong_model,
                elapsed_ms=15.0,
                expected_gguf_sha256=sha,
                expected_compute_backend="nvidia-cuda",
                expected_cuda_device_ordinal=0,
                expected_model=bound_model,
            )
            self.assertFalse(rec_wrong_model["passed"])
            self.assertFalse(rec_wrong_model["final_sse_attribution_verified"])
            self.assertTrue(
                any("actual_model" in m for m in rec_wrong_model["attribution_mismatches"]),
                rec_wrong_model,
            )

            # 4. Suite overall pass requires 100% final-SSE attribution across streaming_cases
            suite_report = {
                "direct_cases": [{"passed": True}],
                "streaming_cases": [rec_ok, rec_ok],
                "long_context_cases": [{"passed": True}],
                "agent_episodes": [{"passed": True, "process_tree_cleanup": {"clean": True}}],
                "appended_turn_cache": {
                    "cache_reuse_verified": True,
                    "final_recall_exact": True,
                    "all_turns_attributed": True,
                },
            }
            self.assertTrue(lhb.evaluate_suite_overall_pass(suite_report))
            suite_report["streaming_cases"] = [rec_ok, rec_missing]
            self.assertFalse(lhb.evaluate_suite_overall_pass(suite_report))
        finally:
            srv.shutdown()
            srv.server_close()

    def test_p1_agent_completed_read_only_partial_timeout_and_zero_checkpoint_artifact_mismatches(self) -> None:
        sha = "3e" * 32
        turn_attr = [
            {
                "gguf_sha256": sha,
                "compute_backend": "cpu-simd",
                "cuda_device_ordinal": None,
            }
        ]

        # 1. New COMPLETED_READ_ONLY pass with failure_mode=None passes cleanly
        ro_clean = lhb.classify_agent_receipt(
            requested_model="lfm3-looped",
            expected_gguf_sha256=sha,
            compute_backend="cpu-simd",
            cuda_device_ordinal=None,
            process_exit_code=0,
            timed_out=False,
            raw_stdout=json.dumps(
                {
                    "session_id": "ro-001",
                    "exit_status": 0,
                    "outcome": "COMPLETED_READ_ONLY",
                    "failure_mode": None,
                    "requested_model": "lfm3-looped",
                    "actual_model": "LFM3-Omni-2B-Looped-Latent-v2.1.i1-IQ4_XS.gguf",
                    "requested_model_turns_completed": 2,
                    "turn_attributions": turn_attr,
                    "answer": "SELFWARE_BENCH_OK",
                    "artifact_dir": "/tmp/sw-prof/.selfware/checkpoints/ro-001",
                }
            ),
            expected_exact="SELFWARE_BENCH_OK",
            checkpoint_source_path="/tmp/sw-prof/.selfware/checkpoints/ro-001.json",
        )
        self.assertTrue(ro_clean["passed"], ro_clean)
        self.assertEqual(ro_clean["task_outcome"], "passed")
        self.assertEqual(ro_clean["read_only_completion_semantics"], "completed_read_only")
        self.assertFalse(ro_clean["checkpoint_artifact_mismatch"])
        self.assertTrue(ro_clean["checkpoint_artifact_path_verified"])

        # 2. New COMPLETED_READ_ONLY with non-None failure_mode MUST fail!
        ro_dirty_fm = lhb.classify_agent_receipt(
            requested_model="lfm3-looped",
            expected_gguf_sha256=sha,
            compute_backend="cpu-simd",
            cuda_device_ordinal=None,
            process_exit_code=0,
            timed_out=False,
            raw_stdout=json.dumps(
                {
                    "session_id": "ro-002",
                    "exit_status": 0,
                    "outcome": "COMPLETED_READ_ONLY",
                    "failure_mode": "NO_CHANGES: legacy failure text leaked into new read-only run",
                    "requested_model": "lfm3-looped",
                    "actual_model": "LFM3-Omni-2B-Looped-Latent-v2.1.i1-IQ4_XS.gguf",
                    "requested_model_turns_completed": 2,
                    "turn_attributions": turn_attr,
                    "answer": "SELFWARE_BENCH_OK",
                }
            ),
            expected_exact="SELFWARE_BENCH_OK",
        )
        self.assertFalse(ro_dirty_fm["passed"])
        self.assertEqual(ro_dirty_fm["task_outcome"], "failed_read_only_failure_mode_not_none")

        # 3. Legacy NO_CHANGES transcript still accepted on older transcripts, while NO_CHANGES_REQUIRED_EDIT fails
        ro_legacy = lhb.classify_agent_receipt(
            requested_model="lfm3-looped",
            expected_gguf_sha256=sha,
            compute_backend="cpu-simd",
            cuda_device_ordinal=None,
            process_exit_code=0,
            timed_out=False,
            raw_stdout=json.dumps(
                {
                    "session_id": "ro-legacy",
                    "exit_status": 0,
                    "outcome": "completed",
                    "failure_mode": "NO_CHANGES: completed in 2 turns with 0 mutating tool calls",
                    "requested_model": "lfm3-looped",
                    "actual_model": "LFM3-Omni-2B-Looped-Latent-v2.1.i1-IQ4_XS.gguf",
                    "requested_model_turns_completed": 2,
                    "turn_attributions": turn_attr,
                    "answer": "SELFWARE_BENCH_OK",
                }
            ),
            expected_exact="SELFWARE_BENCH_OK",
        )
        self.assertTrue(ro_legacy["passed"])
        self.assertEqual(ro_legacy["read_only_completion_semantics"], "legacy_no_changes")

        ro_missing_edit = lhb.classify_agent_receipt(
            requested_model="lfm3-looped",
            expected_gguf_sha256=sha,
            compute_backend="cpu-simd",
            cuda_device_ordinal=None,
            process_exit_code=0,
            timed_out=False,
            raw_stdout=json.dumps(
                {
                    "session_id": "ro-req-edit",
                    "exit_status": 0,
                    "outcome": "completed",
                    "failure_mode": "NO_CHANGES_REQUIRED_EDIT: edit task made 0 changes",
                    "requested_model": "lfm3-looped",
                    "actual_model": "LFM3-Omni-2B-Looped-Latent-v2.1.i1-IQ4_XS.gguf",
                    "requested_model_turns_completed": 4,
                    "turn_attributions": turn_attr,
                    "answer": "EDIT_OK",
                }
            ),
            expected_exact="EDIT_OK",
        )
        self.assertFalse(ro_missing_edit["passed"])
        self.assertEqual(ro_missing_edit["task_outcome"], "failed_agent_failure_mode")

        # 4. partial_reconciled_timeout MUST stay strictly distinct from completion (passed=False) even on exit 0!
        for prt_payload in (
            {"outcome": "partial_reconciled_timeout"},
            {"outcome": "completed", "partial_reconciled_timeout": True},
        ):
            prt_rec = lhb.classify_agent_receipt(
                requested_model="bonsai",
                expected_gguf_sha256=sha,
                compute_backend="cpu-simd",
                cuda_device_ordinal=None,
                process_exit_code=0,
                timed_out=False,
                raw_stdout=json.dumps(
                    {
                        "session_id": "prt-1",
                        "exit_status": 0,
                        "requested_model": "bonsai",
                        "actual_model": "Ternary-Bonsai-2.5-27B-PTQ1_0.gguf",
                        "requested_model_turns_completed": 3,
                        "turn_attributions": turn_attr,
                        "answer": "MULTIFILE_EDIT_OK",
                        **prt_payload,
                    }
                ),
                expected_exact="MULTIFILE_EDIT_OK",
                holdout_passed=True,
            )
            self.assertFalse(prt_rec["passed"], prt_payload)
            self.assertEqual(prt_rec["task_outcome"], "partial_reconciled_timeout")

        # 5. Checkpoint source path vs artifact_dir mismatch MUST fail episode & block overall_passed!
        mismatch_rec = lhb.classify_agent_receipt(
            requested_model="lfm3-looped",
            expected_gguf_sha256=sha,
            compute_backend="cpu-simd",
            cuda_device_ordinal=None,
            process_exit_code=0,
            timed_out=False,
            raw_stdout=json.dumps(
                {
                    "session_id": "cp-mis-1",
                    "exit_status": 0,
                    "outcome": "COMPLETED_READ_ONLY",
                    "failure_mode": None,
                    "requested_model": "lfm3-looped",
                    "actual_model": "LFM3-Omni-2B-Looped-Latent-v2.1.i1-IQ4_XS.gguf",
                    "requested_model_turns_completed": 2,
                    "turn_attributions": turn_attr,
                    "answer": "SELFWARE_BENCH_OK",
                    "artifact_dir": "/Users/realhome/.selfware/checkpoints/cp-mis-1",
                }
            ),
            expected_exact="SELFWARE_BENCH_OK",
            checkpoint_source_path="/tmp/isolated-profile/.selfware/checkpoints/cp-mis-1.json",
        )
        self.assertFalse(mismatch_rec["passed"])
        self.assertTrue(mismatch_rec["checkpoint_artifact_mismatch"])
        self.assertEqual(mismatch_rec["task_outcome"], "failed_checkpoint_artifact_path_mismatch")

        tampered_ep = dict(mismatch_rec, passed=True)
        bad_suite = {
            "direct_cases": [{"passed": True}],
            "long_context_cases": [{"passed": True}],
            "agent_episodes": [tampered_ep],
            "appended_turn_cache": {
                "cache_reuse_verified": True,
                "final_recall_exact": True,
                "all_turns_attributed": True,
            },
        }
        self.assertEqual(lhb.count_checkpoint_artifact_mismatches(bad_suite), 1)
        self.assertFalse(lhb.evaluate_suite_overall_pass(bad_suite))

    def test_p2_192_cell_69_remaining_campaign_ledger_and_resumable_execution(self) -> None:
        self.assertEqual(
            lhb.CAMPAIGN_STAGE_EXPECTED_COUNTS,
            {
                "baseline": 12,
                "kv": 96,
                "agents": 12,
                "settings": 12,
                "cache": 24,
                "context": 24,
                "sustained": 12,
            },
        )
        self.assertEqual(sum(lhb.CAMPAIGN_STAGE_EXPECTED_COUNTS.values()), 192)

        # Build the exact 192-configuration / 69-remaining (123 completed, 39 interrupted, 30 not_run) campaign state
        empty_ledger = lhb.build_campaign_coverage_ledger({"runs": {}})
        self.assertEqual(empty_ledger["total_expected"], 192)
        self.assertEqual(empty_ledger["remaining_configurations"], 192)

        target_distribution = {
            "baseline": (8, 4),   # 8 completed, 4 interrupted, 0 not_run
            "kv": (64, 32),       # 64 completed, 32 interrupted, 0 not_run
            "agents": (12, 0),    # 12 completed
            "settings": (12, 0),  # 12 completed
            "cache": (19, 1),     # 19 completed, 1 interrupted, 4 not_run
            "context": (3, 1),    # 3 completed, 1 interrupted, 20 not_run
            "sustained": (5, 1),  # 5 completed, 1 interrupted, 6 not_run
        }
        runs_dict = {}
        by_stage = {}
        for cell in empty_ledger["cells"]:
            by_stage.setdefault(cell["stage"], []).append(cell)
        for stage_name, (n_comp, n_intr) in target_distribution.items():
            st_cells = by_stage[stage_name]
            for c in st_cells[:n_comp]:
                runs_dict[c["canonical_key"]] = {"status": "completed"}
            for c in st_cells[n_comp : n_comp + n_intr]:
                runs_dict[c["canonical_key"]] = {"status": "interrupted"}

        ledger = lhb.build_campaign_coverage_ledger({"runs": runs_dict})
        self.assertEqual(ledger["total_expected"], 192)
        self.assertEqual(ledger["completed_configurations"], 123)
        self.assertEqual(ledger["interrupted_configurations"], 39)
        self.assertEqual(ledger["not_run_configurations"], 30)
        self.assertEqual(ledger["unrun_or_interrupted_configurations"], 69)
        self.assertEqual(ledger["remaining_configurations"], 69)
        # Never score not_run or interrupted as model failure!
        self.assertEqual(ledger["failed_configurations"], 0)
        self.assertEqual(ledger["model_failure_count"], 0)
        self.assertFalse(ledger["not_run_scored_as_failure"])
        self.assertFalse(ledger["interrupted_scored_as_failure"])
        self.assertFalse(ledger["matrix_exhaustive"])

        with tempfile.TemporaryDirectory() as tmp_dir:
            idx_path = Path(tmp_dir) / "run-index.json"
            out_plan = Path(tmp_dir) / "campaign-plan.json"
            idx_path.write_text(json.dumps({"runs": runs_dict}, indent=2), encoding="utf-8")

            # CLI --campaign-index + --campaign-stages inspection
            rc = lhb.main(
                [
                    "--campaign-index",
                    str(idx_path),
                    "--campaign-stages",
                    "baseline,cache",
                    "--output",
                    str(out_plan),
                ]
            )
            self.assertEqual(rc, 0)
            cli_plan = json.loads(out_plan.read_text(encoding="utf-8"))
            self.assertEqual(cli_plan["ledger_before"]["remaining_configurations"], 69)
            self.assertEqual(cli_plan["remaining_in_selected_stages"], 9)

            # Step 1: Deterministically resume just `baseline` + `cache` (9 cells -> 60 remaining)
            visited_keys: list[str] = []
            step1 = lhb.execute_resumable_campaign(
                idx_path,
                stages=["baseline", "cache"],
                cell_runner=lambda cell: (visited_keys.append(cell["canonical_key"]) or {"status": "completed"}),
            )
            self.assertEqual(step1["executed_count"], 9)
            self.assertEqual(step1["ledger_after"]["completed_configurations"], 132)
            self.assertEqual(step1["ledger_after"]["remaining_configurations"], 60)

            # Step 2: Resume all stages to complete the remaining 60 cells -> 192/192 complete, 0 re-runs!
            step2 = lhb.execute_resumable_campaign(
                idx_path,
                cell_runner=lambda cell: (visited_keys.append(cell["canonical_key"]) or {"status": "completed"}),
            )
            self.assertEqual(step2["executed_count"], 60)
            self.assertEqual(len(visited_keys), 69)
            self.assertEqual(len(set(visited_keys)), 69)
            self.assertEqual(step2["ledger_after"]["completed_configurations"], 192)
            self.assertEqual(step2["ledger_after"]["remaining_configurations"], 0)
            self.assertTrue(step2["ledger_after"]["matrix_exhaustive"])

    def test_p2_sample_size_guards_for_sustained_drift_and_memory_leak_and_idle_host_attribution(self) -> None:
        # 1. Sustained drift sample-size guard: < 30 quality cases per half MUST refuse drift claim!
        underpowered_cases = [{"passed": True} for _ in range(29)] + [
            {"passed": False} for _ in range(29)
        ]
        drift_small = lhb.evaluate_sustained_drift(underpowered_cases, min_cases_per_half=30)
        self.assertEqual(drift_small["verdict"], "insufficient_sample_size")
        self.assertFalse(drift_small["drift_claimed"])
        self.assertFalse(drift_small["sample_size_sufficient"])

        # >= 30 cases per half with 20pp drop -> claims drift legitimately
        powered_drift = [{"passed": True} for _ in range(30)] + (
            [{"passed": True} for _ in range(24)] + [{"passed": False} for _ in range(6)]
        )
        drift_yes = lhb.evaluate_sustained_drift(powered_drift, min_cases_per_half=30)
        self.assertTrue(drift_yes["sample_size_sufficient"])
        self.assertTrue(drift_yes["drift_claimed"])
        self.assertEqual(drift_yes["verdict"], "quality_drift_detected")

        # >= 30 cases per half with stable pass rate -> stable_no_drift
        powered_stable = [{"passed": True} for _ in range(30)] + [{"passed": True} for _ in range(30)]
        drift_no = lhb.evaluate_sustained_drift(powered_stable, min_cases_per_half=30)
        self.assertTrue(drift_no["sample_size_sufficient"])
        self.assertFalse(drift_no["drift_claimed"])
        self.assertEqual(drift_no["verdict"], "stable_no_drift")

        # 2. Memory-leak sample-size & duration guard: requires >= 12 post-warmup samples AND >= 900s span!
        # 11 post-warmup samples (+ 2 warmup=True samples) spanning 1500s -> insufficient_sample_size
        too_few_samples = [
            {"warmup": True, "elapsed_seconds": 10.0, "rss_mib": 500.0},
            {"warmup": True, "elapsed_seconds": 30.0, "rss_mib": 510.0},
        ] + [
            {"warmup": False, "elapsed_seconds": 100.0 + i * 140.0, "rss_mib": 520.0 + i * 15.0}
            for i in range(11)
        ]
        leak_too_few = lhb.evaluate_memory_leak_evidence(too_few_samples)
        self.assertEqual(leak_too_few["post_warmup_samples"], 11)
        self.assertEqual(leak_too_few["verdict"], "insufficient_sample_size")
        self.assertFalse(leak_too_few["leak_claimed"])

        # 14 post-warmup samples spanning only 650s (< 900s) -> insufficient_sample_size
        too_short_span = [
            {"warmup": False, "elapsed_seconds": i * 50.0, "rss_mib": 500.0 + i * 10.0}
            for i in range(14)
        ]
        leak_short = lhb.evaluate_memory_leak_evidence(too_short_span)
        self.assertEqual(leak_short["verdict"], "insufficient_sample_size")
        self.assertFalse(leak_short["leak_claimed"])

        # 14 post-warmup samples spanning 1800s with flat memory (~512 MiB) -> no_memory_leak_detected
        flat_timeline = [
            {"warmup": False, "elapsed_seconds": i * 150.0, "rss_mib": 512.0 + (i % 2) * 0.5}
            for i in range(14)
        ]
        leak_flat = lhb.evaluate_memory_leak_evidence(flat_timeline)
        self.assertTrue(leak_flat["sample_size_sufficient"])
        self.assertFalse(leak_flat["leak_claimed"])
        self.assertEqual(leak_flat["verdict"], "no_memory_leak_detected")

        # 13 post-warmup samples spanning 1800s (0.5h) growing +60 MiB monotonically (120 MiB/h >= 64 MiB/h)
        real_leak_timeline = [
            {"warmup": False, "elapsed_seconds": i * 150.0, "rss_mib": 512.0 + i * 5.0}
            for i in range(13)
        ]
        leak_detected = lhb.evaluate_memory_leak_evidence(real_leak_timeline)
        self.assertTrue(leak_detected["sample_size_sufficient"])
        self.assertTrue(leak_detected["leak_claimed"])
        self.assertEqual(leak_detected["verdict"], "memory_leak_detected")
        self.assertGreaterEqual(leak_detected["slope_mib_per_hour"], 119.0)

        # 3. Idle-host & separate per-process (server_pid vs agent_pid) attribution
        mock_mem = {
            4100: {"pid": 4100, "rss_bytes": 4096 * 1024 * 1024, "gpu_used_mib": 6144},
            5200: {"pid": 5200, "rss_bytes": 144 * 1024 * 1024, "gpu_used_mib": 0},
        }
        clean_host = lhb.sample_host_and_process_attribution(
            server_pid=4100,
            agent_pid=5200,
            _mock_running_processes=[
                {"pid": 4100, "name": "selfware", "args": "selfware engine serve"},
                {"pid": 5200, "name": "selfware", "args": "selfware -p task"},
            ],
            _mock_gpu_sample={"present": True, "utilization_pct": 2.0, "compute_apps": [{"pid": 4100, "process_name": "selfware"}]},
            _mock_process_memory=mock_mem,
        )
        self.assertTrue(clean_host["separate_process_attribution"])
        self.assertEqual(clean_host["server_process"]["working_set_mib"], 4096.0)
        self.assertEqual(clean_host["agent_process"]["working_set_mib"], 144.0)
        self.assertFalse(clean_host["host_contended"])
        self.assertFalse(clean_host["repeat_on_idle_host_required"])

        # Competing cs2.exe + concurrent llama-server + non-idle GPU -> host_contended=True & repeat_on_idle_host_required=True
        contended_host = lhb.sample_host_and_process_attribution(
            server_pid=4100,
            agent_pid=5200,
            _mock_running_processes=[
                {"pid": 4100, "name": "selfware.exe", "args": "selfware.exe engine serve"},
                {"pid": 8888, "name": "cs2.exe", "args": "cs2.exe -steam"},
                {"pid": 9999, "name": "llama-server.exe", "args": "llama-server.exe -m other.gguf"},
            ],
            _mock_gpu_sample={"present": True, "utilization_pct": 78.0, "compute_apps": [{"pid": 8888, "process_name": "cs2.exe"}]},
            _mock_process_memory=mock_mem,
        )
        self.assertTrue(contended_host["cs2_active"])
        self.assertTrue(contended_host["concurrent_llama_server_active"])
        self.assertTrue(contended_host["host_contended"])
        self.assertTrue(contended_host["repeat_on_idle_host_required"])


if __name__ == "__main__":
    unittest.main()
