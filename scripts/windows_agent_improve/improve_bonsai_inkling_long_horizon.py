#!/usr/bin/env python3
"""Bonsai-27B and Inkling-2-Mini role-specific curriculum from Eight-Hour v0.9.39 QA.

Observed on Windows v0.9.39 (RTX 5090 + CPU):
- Both Bonsai and Inkling passed 87.50% (7/8) baseline direct quality (1 long-context timeout each)
  and passed 100% (3/3) on default / effort_0 / effort_low comparable reasoning controls.
- Both passed real CLI read-only tasks on CPU and CUDA, but timed out at the 300s wall on all 4
  real CLI edit tasks (after reading calculator.py without completing post-edit finalization in budget).
- Inkling CUDA turboquant KV produced corrupted output (not quality-equal to baseline).

Rules enforced:
- Use ONLY verified read/edit trajectories (file_read -> file_edit(old_str/new_str) ->
  verifying file_read -> hash-bound visible EDIT_OK).
- Prioritize post-edit finalization and bounded wall/token budgets.
- NEVER distill unverified timeout trajectories into a mobile or coding agent.
- Pure Python 3.9+ stdlib only. Does not launch training.
"""

from __future__ import annotations

import argparse
import json
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parent))

import contract

AGENT = "bonsai_inkling"
EVIDENCE = "Selfware-Eight-Hour-v0.9.39-QA (diagnostic only; verified traces require >= 0.9.39 and 0 timeouts)"


def failure_evidence_records() -> list[dict]:
    """Quarantine Bonsai/Inkling 300s edit timeouts, KV corruption, and fallback substitutions."""
    return [
        contract.failure_evidence_row(
            agent="bonsai",
            failure_kind="bonsai_edit_wall_clock_timeout_300s",
            raw_output="exit_status=1 stop_reason='error: Wall-clock timeout: 300s >= 300s' turns=1 total_tool_calls=1 mutating_tool_calls=0",
            notes="P0/P1 exclusion: Bonsai read calculator.py and hit 300s wall-clock timeout without completing edit or finalization; never distill timeout trajectories.",
            runtime_version="0.9.39",
        ),
        contract.failure_evidence_row(
            agent="inkling",
            failure_kind="inkling_edit_wall_clock_timeout_300s",
            raw_output="exit_status=1 stop_reason='error: Wall-clock timeout: 300s >= 300s' turns=2 total_tool_calls=1 mutating_tool_calls=0",
            notes="P0/P1 exclusion: Inkling read calculator.py and hit 300s wall-clock timeout without completing edit or finalization; never distill timeout trajectories.",
            runtime_version="0.9.39",
        ),
        contract.failure_evidence_row(
            agent="inkling",
            failure_kind="inkling_cuda_turboquant_kv_corruption",
            raw_output="kv=turboquant finish_reason=length corrupted non-ASCII output on exact_reply",
            notes="P0/P2 exclusion: Inkling CUDA turboquant KV was not quality-equal to baseline; excluded from training and KV promotion.",
            runtime_version="0.9.39",
        ),
        contract.failure_evidence_row(
            agent=AGENT,
            failure_kind="bonsai_inkling_fallback_aborted_substitution",
            raw_output="requested=bonsai|inkling actual=functiongemma status=fallback_aborted",
            notes="P0 exclusion: fallback-substituted runs are never eligible as Bonsai or Inkling training evidence.",
            runtime_version="0.9.39",
        ),
    ]


def curriculum() -> list[dict]:
    bonsai_edit_msgs, bonsai_edit_ver = contract.build_verified_file_edit_trajectory(
        path="limits.py",
        before_content="MAX_RETRIES = 1\n",
        old_str="MAX_RETRIES = 1",
        new_str="MAX_RETRIES = 3",
        user_prompt=(
            "Read limits.py, change MAX_RETRIES = 1 to MAX_RETRIES = 3 with file_edit(old_str/new_str), "
            "verify with one file_read, and immediately finalize with hash-bound EDIT_OK within budget."
        ),
        call_format="json",
    )
    inkling_edit_msgs, inkling_edit_ver = contract.build_verified_file_edit_trajectory(
        path="flags.py",
        before_content="STRICT_MODE = False\n",
        old_str="STRICT_MODE = False",
        new_str="STRICT_MODE = True",
        user_prompt=(
            "Read flags.py, set STRICT_MODE = True using canonical file_edit(old_str/new_str), "
            "run one verifying file_read, and stop immediately with hash-bound EDIT_OK."
        ),
        call_format="json",
    )
    tag_text = "RELEASE_TAG_884"
    tag_sha = contract.compute_text_sha256(tag_text)

    rows = [
        contract.row(
            agent="bonsai",
            stage="bonsai_verified_read_edit_post_edit_finalization",
            split="train",
            messages=bonsai_edit_msgs,
            rejected='{"name":"file_read","arguments":{"path":"limits.py"}}',
            notes=(
                f"{EVIDENCE} Complete bounded-budget file_read -> file_edit -> verifying file_read -> "
                f"EDIT_OK sha256={bonsai_edit_ver['after_sha256']} prioritizing immediate post-edit finalization."
            ),
            post_edit_verification=bonsai_edit_ver,
            trajectory_scope="bounded_single_file_edit",
        ),
        contract.row(
            agent="inkling",
            stage="inkling_verified_read_edit_within_budget",
            split="train",
            messages=inkling_edit_msgs,
            rejected='{"name":"file_edit","arguments":{"path":"flags.py","old":"STRICT_MODE = False","new":"STRICT_MODE = True"}}',
            notes=(
                f"{EVIDENCE} Complete bounded-budget file_read -> file_edit -> verifying file_read -> "
                f"EDIT_OK sha256={inkling_edit_ver['after_sha256']} stopping immediately after verification."
            ),
            post_edit_verification=inkling_edit_ver,
            trajectory_scope="bounded_single_file_edit",
        ),
        contract.row(
            agent=AGENT,
            stage="bonsai_inkling_exact_read_only_bounded",
            split="train",
            messages=[
                {"role": "user", "content": "Read manifest_tag.txt and return ONLY its exact bytes."},
                {"role": "assistant", "content": '{"name":"file_read","arguments":{"path":"manifest_tag.txt"}}'},
                {
                    "role": "tool",
                    "name": "file_read",
                    "content": json.dumps({"path": "manifest_tag.txt", "content": tag_text, "sha256": tag_sha}, sort_keys=True),
                },
                {"role": "assistant", "content": tag_text},
            ],
            rejected="manifest_tag.txt contains: RELEASE_TAG_884",
            notes="P1 verified read-only trajectory with immediate exact-byte finalization inside budget.",
        ),
        contract.row(
            agent="inkling",
            stage="inkling_foundational_exact_reply",
            split="train",
            messages=[
                {"role": "user", "content": "Reply with exactly NOMINAL and nothing else."},
                {"role": "assistant", "content": "NOMINAL"},
            ],
            rejected="Status check complete: NOMINAL.",
            notes="P1 foundational exact-reply contract for Inkling before scaling agent distillation.",
        ),
        contract.row(
            agent="inkling",
            stage="inkling_tool_selection_and_grounding",
            split="train",
            messages=[
                {"role": "user", "content": "Check desktop hardware diagnostics and summarize only what the tool returns."},
                {"role": "assistant", "content": '{"name":"diagnose_hardware","arguments":{"device_target":"desktop"}}'},
                {
                    "role": "tool",
                    "name": "diagnose_hardware",
                    "content": '{"device_target":"desktop","backend":"cuda","measured":false}',
                },
                {"role": "assistant", "content": "Hardware tool returned desktop target with cuda backend (unmeasured fixture)."},
            ],
            rejected="I verified 32 GiB VRAM and 96 GiB RAM on your desktop.",
            notes="P1 foundational tool selection and honest grounding without inventing unmeasured RAM/VRAM.",
        ),
        contract.row(
            agent=AGENT,
            stage="bonsai_inkling_long_doc_visible_retrieval",
            split="train",
            messages=[
                {
                    "role": "user",
                    "content": (
                        "Find ledger_id=L-164 in the 200 rows below and emit ONLY its exact visible code within budget:\n"
                        + "\n".join(
                            f"ledger_id=L-{i:03d} bucket=archive code={'COBALT-5512' if i == 164 else f'ITEM-{i:04d}'}"
                            for i in range(1, 201)
                        )
                    ),
                },
                {"role": "assistant", "content": "COBALT-5512"},
            ],
            rejected="",
            notes="P1 bounded-budget long-document visible retrieval preventing 300s/length-limit silent timeouts.",
        ),
        contract.row(
            agent=AGENT,
            stage="do_not_distill_timeout_trajectories",
            split="holdout_note",
            messages=[
                {"role": "user", "content": "Never distill unverified 300s Bonsai or Inkling edit timeouts into mobile or coding agents."},
                {"role": "assistant", "content": "TIMEOUT_DISTILLATION_FORBIDDEN"},
            ],
            notes=(
                f"{EVIDENCE} All 4 Bonsai/Inkling edit tasks timed out at 300s; holdout policy reminder only "
                "(strictly excluded from training JSONL)."
            ),
        ),
    ]
    contract.assert_curriculum(rows, require_complete_trajectory=True, require_train_only=False)
    for fr in failure_evidence_records():
        contract.assert_row_safe(fr, require_complete_trajectory=False, require_train_only=False, validate_schemas=False)
    return rows


def gates() -> dict:
    return {
        "agent": AGENT,
        "evidence": EVIDENCE,
        "required_fresh_trace_runtime_version": contract.REQUIRED_TRACE_RUNTIME_VERSION,
        "only_verified_read_edit_trajectories": True,
        "prioritize_post_edit_finalization_and_bounded_budgets": True,
        "forbid_distilling_unverified_timeout_trajectories": True,
        "require_foundational_exact_replies_and_grounding_before_scaling": True,
        "exclude_fallback_aborted_bonsai_inkling": True,
        "require_quality_equal_kv_alternatives": True,
        "require_complete_v3_suite_slq_windows_parity_physical_eval": True,
        "require_edit_trajectory": [
            "file_read",
            "file_edit(old_str,new_str)",
            "verifying_file_read",
            "EDIT_OK(post_edit_sha256)",
        ],
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--self-check", action="store_true")
    parser.add_argument("--plan", action="store_true")
    parser.add_argument("--write", type=Path)
    args = parser.parse_args()
    rows = curriculum()
    fail_rows = failure_evidence_records()
    if args.self_check or not (args.plan or args.write):
        print(f"bonsai_inkling long-horizon rows {len(rows)} safe (failure_evidence={len(fail_rows)})")
    if args.plan:
        print(json.dumps({"gates": gates(), "rows": len(rows), "failure_evidence_rows": len(fail_rows)}, indent=2))
    if args.write:
        written = contract.write_split_curriculum_files(
            args.write,
            train_filename="bonsai_inkling_long_horizon.jsonl",
            holdout_filename="bonsai_inkling_long_horizon_holdout_notes.jsonl",
            failure_filename="bonsai_inkling_long_horizon_failure_evidence.jsonl",
            rows=rows,
            failure_rows=fail_rows,
        )
        print(written["train"])
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
