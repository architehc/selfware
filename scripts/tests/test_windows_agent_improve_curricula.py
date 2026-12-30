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
import generate_v0939_traces  # noqa: E402
import improve_bonsai_inkling_long_horizon  # noqa: E402
import improve_functiongemma_agent  # noqa: E402
import improve_functiongemma_long_horizon  # noqa: E402
import improve_lfm3_omni_agent  # noqa: E402
import improve_lfm3_omni_long_horizon  # noqa: E402
import improve_lfm3_slq_agent  # noqa: E402
import improve_lfm3_slq_long_horizon  # noqa: E402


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

    def test_malformed_legacy_functiongemma_old_new_row_fails_assert_curriculum(self) -> None:
        """Exact original malformed FunctionGemma long-horizon row MUST fail corrected assert_curriculum."""
        legacy_row = contract.row(
            agent="functiongemma",
            stage="emit_edit_call",
            split="train",
            messages=[
                {"role": "user", "content": "Change return 1 to return 2 in calculator.py."},
                {
                    "role": "assistant",
                    "content": json.dumps(
                        {
                            "name": "file_edit",
                            "arguments": {"path": "calculator.py", "old": "return 1", "new": "return 2"},
                        }
                    ),
                },
            ],
            rejected="MAX_ITERATIONS with 0 tool calls",
            notes="legacy malformed FunctionGemma row",
        )
        with self.assertRaisesRegex(ValueError, "old_str/new_str"):
            contract.assert_curriculum([legacy_row])

    def test_file_edit_and_edit_ok_require_full_4_step_hash_bound_trajectory(self) -> None:
        msgs, ver = contract.build_verified_file_edit_trajectory(
            path="calculator.py",
            before_content="def answer():\n    return 1\n",
            old_str="return 1",
            new_str="return 2",
            user_prompt="Read calculator.py, update return 1 to return 2, verify via file_read, and emit hash-bound EDIT_OK.",
            call_format="json",
        )
        good_row = contract.row(
            agent="lfm3_slq",
            stage="good_edit",
            split="train",
            messages=msgs,
            notes="verified hash-bound edit",
            post_edit_verification=ver,
        )
        self.assertEqual(contract.assert_curriculum([good_row], require_train_only=True), 1)

        # 1. Missing initial file_read before file_edit -> fail
        no_pre_read = contract.row(
            agent="lfm3_slq",
            stage="no_pre_read",
            split="train",
            messages=[msgs[0]] + msgs[3:],
            notes="missing initial file_read",
            post_edit_verification=ver,
        )
        with self.assertRaisesRegex(ValueError, "initial file_read"):
            contract.assert_curriculum([no_pre_read])

        # 2. Missing verifying file_read after file_edit -> fail
        no_post_read = contract.row(
            agent="lfm3_slq",
            stage="no_post_read",
            split="train",
            messages=msgs[:5] + [msgs[-1]],
            notes="missing verifying file_read",
            post_edit_verification=ver,
        )
        with self.assertRaisesRegex(ValueError, "verifying file_read"):
            contract.assert_curriculum([no_post_read])

        # 3. Bare EDIT_OK without actual post-edit SHA-256 hash -> fail
        unbound_msgs = list(msgs[:-1]) + [{"role": "assistant", "content": "EDIT_OK"}]
        unbound_row = contract.row(
            agent="lfm3_slq",
            stage="unbound_edit_ok",
            split="train",
            messages=unbound_msgs,
            notes="unbound EDIT_OK",
            post_edit_verification=ver,
        )
        with self.assertRaisesRegex(ValueError, "not bound to actual post-edit file SHA-256"):
            contract.assert_curriculum([unbound_row])

        # 4. Wrong post-edit hash bound to EDIT_OK -> fail
        wrong_hash = "0" * 64
        wrong_msgs = list(msgs[:-1]) + [{"role": "assistant", "content": f"EDIT_OK sha256={wrong_hash}"}]
        wrong_row = contract.row(
            agent="lfm3_slq",
            stage="wrong_hash_edit_ok",
            split="train",
            messages=wrong_msgs,
            notes="wrong hash",
            post_edit_verification=ver,
        )
        with self.assertRaisesRegex(ValueError, "not bound to actual post-edit file SHA-256"):
            contract.assert_curriculum([wrong_row])

    def test_orphan_tool_turn_dangling_call_and_holdout_leakage_rejected(self) -> None:
        orphan_tool = contract.row(
            agent="lfm3_slq",
            stage="orphan_tool",
            split="train",
            messages=[
                {"role": "user", "content": "Read bench.txt."},
                {"role": "tool", "content": "SELFWARE_BENCH_OK"},
                {"role": "assistant", "content": "SELFWARE_BENCH_OK"},
            ],
            notes="orphan tool turn",
        )
        with self.assertRaisesRegex(ValueError, "Incomplete tool-result context"):
            contract.assert_curriculum([orphan_tool])

        dangling_call = contract.row(
            agent="lfm3_slq",
            stage="dangling_call",
            split="train",
            messages=[
                {"role": "user", "content": "Read notes.txt."},
                {"role": "assistant", "content": '{"name":"file_read","arguments":{"path":"notes.txt"}}'},
            ],
            notes="dangling tool call",
        )
        with self.assertRaisesRegex(ValueError, "dangling tool call"):
            contract.assert_curriculum([dangling_call])

        holdout_note = contract.row(
            agent="lfm3_omni",
            stage="holdout_only",
            split="holdout_note",
            messages=[
                {"role": "user", "content": "Keep anchor intact."},
                {"role": "assistant", "content": "ANCHOR_UNCHANGED"},
            ],
            notes="holdout note",
        )
        with self.assertRaisesRegex(ValueError, "Non-train row"):
            contract.assert_curriculum([holdout_note], require_train_only=True)

        fail_ev = contract.failure_evidence_row(
            agent="functiongemma",
            failure_kind="bonsai_fallback_aborted",
            raw_output="fallback_aborted",
            notes="failure evidence",
            runtime_version="0.9.34",
        )
        with self.assertRaisesRegex(ValueError, "failure_evidence_only"):
            contract.assert_curriculum([fail_ev], require_train_only=True)

    def test_v0939_trace_provenance_and_quarantine_gate(self) -> None:
        res = generate_v0939_traces.self_check()
        self.assertTrue(res["ok"])
        self.assertEqual(res["required_runtime_version"], "0.9.39")

        # Stale 0.9.34, fallback-aborted Bonsai/Inkling, unresolved SLQ divergence, and ALL 5 P0 exclusions MUST fail closed
        for bad_prov, pat in (
            ({"runtime_version": "0.9.34", "exit_code": 0}, "below required 0.9.39"),
            ({"runtime_version": "0.9.39", "requested_model": "bonsai", "actual_model": "functiongemma", "fallback_aborted": True}, "fallback-aborted"),
            ({"runtime_version": "0.9.39", "requested_model": "inkling", "actual_model": "functiongemma"}, "fallback-substituted"),
            ({"runtime_version": "0.9.39", "requested_model": "slq", "actual_model": "slq", "backend_divergence_unresolved": True}, "unresolved backend divergence"),
            ({"runtime_version": "0.9.39", "requested_model": "slq", "actual_model": "slq", "cpu_vs_cuda_parity_verified": False}, "CPU vs CUDA parity"),
            # P0 #1: Timeout trajectory even when exit_code=0 or files_changed=1
            ({"runtime_version": "0.9.39", "stop_reason": "error: Wall-clock timeout: 300s >= 300s", "exit_code": 0}, "timeout trajectory"),
            ({"runtime_version": "0.9.39", "failure_class": "client_timeout", "exit_code": 0}, "timeout trajectory"),
            # P0 #2: Host-assisted FunctionGemma deterministic edit / 0-turn mutation
            ({"runtime_version": "0.9.39", "host_assisted": True, "eval_validity": "host_assisted_not_independent_model_eval"}, "host-assisted"),
            ({"runtime_version": "0.9.39", "files_changed": 1, "num_turns": 0, "exit_code": 0}, "0-turn mutated trace"),
            # P0 #3: SLQ CUDA effort/configuration mismatch
            ({"runtime_version": "0.9.39", "requested_model": "slq", "actual_model": "slq", "device": "cuda", "enable_thinking": False}, "effort_0 configuration mismatch"),
            ({"runtime_version": "0.9.39", "requested_model": "slq", "actual_model": "slq", "device": "cuda", "reasoning_effort": 0}, "effort_0 configuration mismatch"),
            # P0 #4: Hidden reasoning containing answer with no visible response
            ({"runtime_version": "0.9.39", "finish_reason": "length", "reasoning_characters": 1224, "visible_content": ""}, "hidden-reasoning-only"),
            ({"runtime_version": "0.9.39", "visible_response_present": False}, "hidden-reasoning-only"),
            # P0 #5: Synthetic execution or approval receipts
            ({"runtime_version": "0.9.39", "synthetic_execution_receipt": True}, "synthetic execution or approval"),
            ({"runtime_version": "0.9.39", "synthetic_approval_receipt": True}, "synthetic execution or approval"),
        ):
            with self.assertRaisesRegex(ValueError, pat):
                contract.assert_trace_eligible_for_training(bad_prov, agent="lfm3_slq")

        # P1 8-point acceptance receipt verification (pass when complete; fail-closed on any missing criterion or host assistance)
        good_sha = "a" * 64
        good_scorer_sha = "b" * 64
        good_receipt = contract.build_8point_acceptance_receipt(
            exact_tool_and_call_count_verified=True,
            exact_argument_semantics_verified=True,
            actual_execution_verified=True,
            exact_protected_state_verified=True,
            zero_unauthorized_effects_verified=True,
            visible_exact_response_verified=True,
            efficient_termination_verified=True,
            requested_model="lfm3-looped",
            actual_model="LFM3-Omni-2B",
            compute_backend="nvidia-cuda",
            gguf_sha256=good_sha,
            scorer_id="selfware.v0939_trace_eligibility_8point.v2",
            scorer_sha256=good_scorer_sha,
            runtime_version="0.9.39",
            host_assisted=False,
        )
        contract.assert_8point_acceptance_verified(good_receipt)

        bad_host_receipt = dict(good_receipt, host_assisted=True, independent_model_capability=False)
        with self.assertRaisesRegex(ValueError, "Host-assisted"):
            contract.assert_8point_acceptance_verified(bad_host_receipt)

        bad_unauth_receipt = dict(good_receipt, unauthorized_effects_count=1)
        with self.assertRaisesRegex(ValueError, "unauthorized_effects_count"):
            contract.assert_8point_acceptance_verified(bad_unauth_receipt)

        bad_len_receipt = dict(good_receipt, finish_reason="length")
        with self.assertRaisesRegex(ValueError, "length-truncated"):
            contract.assert_8point_acceptance_verified(bad_len_receipt)

        # classify_trace_for_training enforces exact call count, host-assisted quarantine, and attaches 8-point receipt
        ok_tr, rec_tr, err_tr = generate_v0939_traces.classify_trace_for_training(
            agent="lfm3_slq",
            stage="verified_read",
            split="train",
            messages=[
                {"role": "user", "content": "Read note.txt."},
                {"role": "assistant", "content": '{"name":"file_read","arguments":{"path":"note.txt"}}'},
                {"role": "tool", "name": "file_read", "content": '{"path":"note.txt","content":"OK_939","sha256":"' + contract.compute_text_sha256("OK_939") + '"}'},
                {"role": "assistant", "content": "OK_939"},
            ],
            trace_provenance={
                "runtime_version": "0.9.39",
                "requested_model": "lfm3",
                "actual_model": "LFM3 1.7B",
                "compute_backend": "apple-metal",
                "gguf_sha256": good_sha,
                "host_assisted": False,
                "eval_validity": "valid_model_eval",
                "exit_code": 0,
            },
            notes="verified read",
            execution_verified=True,
            expected_tools=("file_read",),
            expected_call_count=1,
            expected_exact_final="OK_939",
            require_8point_acceptance=True,
        )
        self.assertTrue(ok_tr, err_tr)
        self.assertIn("acceptance_receipt", rec_tr)
        self.assertTrue(rec_tr["acceptance_receipt"]["identity_verified"])
        self.assertFalse(rec_tr["acceptance_receipt"]["host_assisted"])

        # Host-assisted FunctionGemma edit trace is strictly quarantined
        ok_ha, rec_ha, err_ha = generate_v0939_traces.classify_trace_for_training(
            agent="functiongemma",
            stage="fg_host_assisted",
            split="train",
            messages=[
                {"role": "user", "content": "Edit calculator.py."},
                {"role": "assistant", "content": "EDIT_OK"},
            ],
            trace_provenance={
                "runtime_version": "0.9.39",
                "requested_model": "functiongemma",
                "actual_model": "Functiongemma-270M-It",
                "compute_backend": "nvidia-cuda",
                "gguf_sha256": good_sha,
                "host_assisted": True,
                "eval_validity": "host_assisted_not_independent_model_eval",
                "exit_code": 0,
            },
            notes="host-assisted edit must quarantine",
            execution_verified=True,
            require_8point_acceptance=True,
        )
        self.assertFalse(ok_ha)
        self.assertEqual(rec_ha["evidence_role"], "failure_evidence_only")
        self.assertIn("host_assisted", str(err_ha).lower())


class TestWindowsAgentImproveCurriculaScripts(unittest.TestCase):
    def test_in_process_curricula_and_gates_validate_cleanly(self) -> None:
        specs = [
            (improve_lfm3_slq_agent, "lfm3_slq", 6),
            (improve_lfm3_omni_agent, "lfm3_omni", 5),
            (improve_functiongemma_agent, "functiongemma", 7),
            (improve_functiongemma_long_horizon, "functiongemma", 16),
            (improve_lfm3_omni_long_horizon, "lfm3_omni", 11),
            (improve_lfm3_slq_long_horizon, "lfm3_slq", 9),
        ]
        for mod, expected_agent, expected_min_rows in specs:
            with self.subTest(agent=f"{expected_agent}:{mod.__name__}"):
                rows = mod.curriculum()
                self.assertGreaterEqual(len(rows), expected_min_rows)
                self.assertEqual(contract.assert_curriculum(rows, require_complete_trajectory=True), len(rows))
                train_only = [r for r in rows if r.get("split") == "train"]
                self.assertGreater(len(train_only), 0)
                self.assertEqual(
                    contract.assert_curriculum(train_only, require_complete_trajectory=True, require_train_only=True),
                    len(train_only),
                )
                for item in rows:
                    self.assertEqual(item["agent"], expected_agent)
                    self.assertIs(item["measured"], False)
                    self.assertIs(item["sha256_verified"], False)
                gates = mod.gates()
                self.assertEqual(gates["agent"], expected_agent)
                self.assertEqual(gates["required_fresh_trace_runtime_version"], "0.9.39")
                self.assertIs(gates["exclude_fallback_aborted_bonsai_inkling"], True)

        # Verify P1 role-specific upgrades across FunctionGemma, LFM3/SLQ, Omni, and Bonsai/Inkling
        fg_lh_rows = improve_functiongemma_long_horizon.curriculum()
        fg_lh_stages = {r["stage"] for r in fg_lh_rows}
        self.assertIn("preserve_exact_json_anchor", fg_lh_stages)
        self.assertIn("preserve_native_function_selection_anchor", fg_lh_stages)
        self.assertIn("distractor_tool_select_file_read", fg_lh_stages)
        self.assertIn("distractor_tool_select_diagnose_env", fg_lh_stages)
        fg_edit_row = next(r for r in fg_lh_rows if r["stage"] == "emit_verified_edit_trajectory")
        self.assertEqual(fg_edit_row.get("trajectory_scope"), "bounded_single_file_edit")
        fg_lh_gates = improve_functiongemma_long_horizon.gates()
        self.assertIs(fg_lh_gates["bounded_router_role_only"], True)
        self.assertIs(fg_lh_gates["forbid_open_ended_multifile_coding"], True)
        self.assertIs(fg_lh_gates["exclude_host_assisted_edits_as_independent_model_proof"], True)
        self.assertIs(fg_lh_gates["distractor_tools_before_tool_count_scaling"], True)
        self.assertIs(fg_lh_gates["separate_structured_json_422_from_over_refusal_and_malformed"], True)
        fg_fail_kinds = {r["failure_kind"] for r in improve_functiongemma_long_horizon.failure_evidence_records()}
        self.assertIn("structured_json_runtime_http_422", fg_fail_kinds)
        self.assertIn("model_over_refusal_benign_prompt", fg_fail_kinds)
        self.assertIn("model_malformed_json_output", fg_fail_kinds)
        self.assertIn("host_assisted_functiongemma_edit_not_independent_model_eval", fg_fail_kinds)

        slq_lh_stages = {r["stage"] for r in improve_lfm3_slq_long_horizon.curriculum()}
        self.assertIn("adaptive_reasoning_early_termination", slq_lh_stages)
        self.assertIn("long_context_visible_answer_no_truncation", slq_lh_stages)
        self.assertIn("read_only_exact_framing_no_duplication", slq_lh_stages)
        slq_fail_kinds = {r["failure_kind"] for r in improve_lfm3_slq_long_horizon.failure_evidence_records()}
        self.assertIn("slq_cuda_effort_config_mismatch_effort_0", slq_fail_kinds)
        self.assertIn("lfm3_slq_hidden_reasoning_length_limit_empty_visible", slq_fail_kinds)
        self.assertIs(improve_lfm3_slq_long_horizon.gates()["resolve_slq_cuda_effort_config_before_training_blame"], True)

        omni_lh_stages = {r["stage"] for r in improve_lfm3_omni_long_horizon.curriculum()}
        self.assertIn("omni_anchor_exact_reply", omni_lh_stages)
        self.assertIn("omni_anchor_exact_json", omni_lh_stages)
        self.assertIn("omni_anchor_multi_turn_recall", omni_lh_stages)
        self.assertIn("omni_anchor_tool_result_grounding", omni_lh_stages)
        self.assertIn("omni_arithmetic_scalar_miss_1", omni_lh_stages)
        self.assertIn("omni_long_context_mid_needle", omni_lh_stages)
        self.assertIn("omni_long_context_late_needle", omni_lh_stages)
        self.assertIs(improve_lfm3_omni_long_horizon.gates()["preserve_direct_strengths"], True)
        self.assertIs(improve_lfm3_omni_long_horizon.gates()["direct_anchor_replay_enabled"], True)

        bi_rows = improve_bonsai_inkling_long_horizon.curriculum()
        self.assertGreaterEqual(len(bi_rows), 7)
        self.assertEqual(contract.assert_curriculum(bi_rows, require_complete_trajectory=True), len(bi_rows))
        bi_train = [r for r in bi_rows if r.get("split") == "train"]
        self.assertEqual(contract.assert_curriculum(bi_train, require_complete_trajectory=True, require_train_only=True), len(bi_train))
        bi_stages = {r["stage"] for r in bi_rows}
        self.assertIn("bonsai_verified_read_edit_post_edit_finalization", bi_stages)
        self.assertIn("inkling_verified_read_edit_within_budget", bi_stages)
        self.assertIn("bonsai_inkling_long_doc_visible_retrieval", bi_stages)
        bi_fail_kinds = {r["failure_kind"] for r in improve_bonsai_inkling_long_horizon.failure_evidence_records()}
        self.assertIn("bonsai_edit_wall_clock_timeout_300s", bi_fail_kinds)
        self.assertIn("inkling_edit_wall_clock_timeout_300s", bi_fail_kinds)
        self.assertIn("inkling_cuda_turboquant_kv_corruption", bi_fail_kinds)
        self.assertIs(improve_bonsai_inkling_long_horizon.gates()["forbid_distilling_unverified_timeout_trajectories"], True)

    def test_cli_self_check_plan_and_write_for_all_six_curricula(self) -> None:
        scripts = [
            (
                IMPROVE_DIR / "improve_lfm3_slq_agent.py",
                "lfm3_slq",
                "lfm3_slq_curriculum.jsonl",
                None,
                "lfm3_slq_failure_evidence.jsonl",
            ),
            (
                IMPROVE_DIR / "improve_lfm3_omni_agent.py",
                "lfm3_omni",
                "lfm3_omni_curriculum.jsonl",
                "lfm3_omni_holdout_notes.jsonl",
                "lfm3_omni_failure_evidence.jsonl",
            ),
            (
                IMPROVE_DIR / "improve_functiongemma_agent.py",
                "functiongemma",
                "functiongemma_curriculum.jsonl",
                "functiongemma_holdout_eval_only.jsonl",
                "functiongemma_failure_evidence.jsonl",
            ),
            (
                IMPROVE_DIR / "improve_functiongemma_long_horizon.py",
                "functiongemma",
                "functiongemma_long_horizon.jsonl",
                None,
                "functiongemma_long_horizon_failure_evidence.jsonl",
            ),
            (
                IMPROVE_DIR / "improve_lfm3_omni_long_horizon.py",
                "lfm3_omni",
                "lfm3_omni_long_horizon.jsonl",
                "lfm3_omni_long_horizon_holdout_notes.jsonl",
                "lfm3_omni_long_horizon_failure_evidence.jsonl",
            ),
            (
                IMPROVE_DIR / "improve_lfm3_slq_long_horizon.py",
                "lfm3_slq",
                "lfm3_slq_long_horizon.jsonl",
                "lfm3_slq_long_horizon_holdout_notes.jsonl",
                "lfm3_slq_long_horizon_failure_evidence.jsonl",
            ),
            (
                IMPROVE_DIR / "improve_bonsai_inkling_long_horizon.py",
                "bonsai_inkling",
                "bonsai_inkling_long_horizon.jsonl",
                "bonsai_inkling_long_horizon_holdout_notes.jsonl",
                "bonsai_inkling_long_horizon_failure_evidence.jsonl",
            ),
        ]

        with tempfile.TemporaryDirectory() as tmp_dir:
            out_dir = Path(tmp_dir)
            for script_path, agent_name, expected_filename, holdout_filename, failure_filename in scripts:
                with self.subTest(script=script_path.name):
                    # 1. --self-check
                    chk = subprocess.run(
                        [sys.executable, str(script_path), "--self-check"],
                        capture_output=True,
                        text=True,
                        check=True,
                    )
                    self.assertIn(agent_name, chk.stdout)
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

                    # 3. --write into TemporaryDirectory (train split + isolated holdout & failure evidence)
                    target_subdir = out_dir / script_path.stem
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
                        self.assertNotEqual(train_row.get("evidence_role"), "failure_evidence_only")
                    self.assertEqual(
                        contract.assert_curriculum(lines, require_complete_trajectory=True, require_train_only=True),
                        len(lines),
                    )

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

                    if failure_filename is not None:
                        fail_path = target_subdir / failure_filename
                        self.assertTrue(fail_path.is_file(), f"missing {fail_path}")
                        fail_lines = [
                            json.loads(line)
                            for line in fail_path.read_text(encoding="utf-8").splitlines()
                            if line.strip()
                        ]
                        self.assertGreater(len(fail_lines), 0)
                        for fr in fail_lines:
                            self.assertEqual(fr.get("evidence_role"), "failure_evidence_only")
                            self.assertIs(fr.get("eligible_for_positive_sft"), False)

                    self.assertEqual(len(lines) + len(holdout_lines), parsed_plan["rows"])


if __name__ == "__main__":
    unittest.main()
