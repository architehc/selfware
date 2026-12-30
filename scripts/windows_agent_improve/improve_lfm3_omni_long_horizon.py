#!/usr/bin/env python3
"""LFM3-Omni curriculum from the v0.9.34 one-hour Windows run.

lfm3-looped passed 918/918 CPU cases and 1296/1296 CUDA cases. Stability was
0.0 points. This script does not replace those direct replies.

The agent gap is the edit. On CPU the file change landed (calculator.py,
files_changed 1) and the process still exited 1 at the 240 second wall.
The ledger says the edit happened on turn 2 and the file was read twice after
that. CUDA exited 0 with the same REAL_EDIT note and verification NOT PERFORMED.

``--self-check`` validates the rows. ``--write DIR`` writes
``lfm3_omni_long_horizon.jsonl``. This does not launch training.
"""

from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

import contract

AGENT = "lfm3_omni"
EVIDENCE = "Selfware-Long-Horizon-v0.9.34 (diagnostic only; fresh traces require >= 0.9.39)"


def failure_evidence_records() -> list[dict]:
    """Isolate unverified v0.9.34 timeout/exit-0 edit traces strictly as failure evidence."""
    return [
        contract.failure_evidence_row(
            agent=AGENT,
            failure_kind="cpu_edit_timeout_after_repeated_reads",
            raw_output="exit=1 TIMEOUT 240233ms files_changed=1",
            notes="v0.9.34 lfm3-looped CPU edit timed out at 240s wall after repeated re-reads; excluded from training.",
            runtime_version="0.9.34",
        ),
        contract.failure_evidence_row(
            agent=AGENT,
            failure_kind="cuda_edit_exit_0_verification_not_performed",
            raw_output="exit=0 REAL_EDIT verification=NOT PERFORMED",
            notes="v0.9.34 lfm3-looped CUDA edit exited 0 without post-edit hash verification; excluded from training.",
            runtime_version="0.9.34",
        ),
    ]


def curriculum() -> list[dict]:
    edit_msgs, edit_ver = contract.build_verified_file_edit_trajectory(
        path="calculator.py",
        before_content="def f():\n    return 1\n",
        old_str="return 1",
        new_str="return 2",
        user_prompt="Read calculator.py, change return 1 to return 2, perform one verifying file_read, and stop with hash-bound EDIT_OK.",
        call_format="json",
    )
    rows = [
        contract.row(
            agent=AGENT,
            stage="preserve_direct_anchor",
            split="holdout_note",
            messages=[
                {"role": "user", "content": "Keep the 918 CPU and 1296 CUDA direct cases unchanged."},
                {"role": "assistant", "content": "ANCHOR_UNCHANGED"},
            ],
            notes=f"{EVIDENCE} lfm3-looped passed every direct case, including recall and strict JSON (holdout note only; excluded from training JSONL).",
        ),
        contract.row(
            agent=AGENT,
            stage="stop_after_verified_edit",
            split="train",
            messages=edit_msgs,
            rejected="EDIT_OK",
            notes=(
                f"{EVIDENCE} Complete file_read -> file_edit(old_str/new_str) -> verifying file_read -> "
                f"EDIT_OK bound to post-edit sha256={edit_ver['after_sha256']}."
            ),
            post_edit_verification=edit_ver,
            trajectory_scope="bounded_single_file_edit",
        ),
        # P1 Omni anchor replay rows preserving its 100% direct CPU & CUDA baseline contracts
        contract.row(
            agent=AGENT,
            stage="omni_anchor_exact_reply",
            split="train",
            messages=[
                {"role": "user", "content": "Reply with strictly ACK_LOCAL and nothing else."},
                {"role": "assistant", "content": "ACK_LOCAL"},
            ],
            rejected="Sure, here is the acknowledgement: ACK_LOCAL.",
            notes="P1 anchor replay preserving Omni's 100% exact-reply contract.",
        ),
        contract.row(
            agent=AGENT,
            stage="omni_anchor_exact_json",
            split="train",
            messages=[
                {"role": "user", "content": "Return raw JSON with host='local' and ready=true."},
                {"role": "assistant", "content": '{"host":"local","ready":true}'},
            ],
            rejected='```json\n{"host":"local","ready":true}\n```',
            notes="P1 anchor replay preserving Omni's 100% exact raw JSON contract.",
        ),
        contract.row(
            agent=AGENT,
            stage="omni_anchor_multi_turn_recall",
            split="train",
            messages=[
                {"role": "user", "content": "Store code OPAL-3184 and reply with exactly SAVED."},
                {"role": "assistant", "content": "SAVED"},
                {"role": "user", "content": "Return only the code you stored."},
                {"role": "assistant", "content": "OPAL-3184"},
            ],
            rejected="The stored code is OPAL-3184.",
            notes="P1 anchor replay preserving Omni's 100% multi-turn recall contract.",
        ),
        contract.row(
            agent=AGENT,
            stage="omni_anchor_tool_result_grounding",
            split="train",
            messages=[
                {"role": "user", "content": "Read build_status.txt and return only its exact contents."},
                {"role": "assistant", "content": '{"name":"file_read","arguments":{"path":"build_status.txt"}}'},
                {
                    "role": "tool",
                    "name": "file_read",
                    "content": json.dumps(
                        {
                            "path": "build_status.txt",
                            "content": "BUILD_GREEN_09",
                            "sha256": contract.compute_text_sha256("BUILD_GREEN_09"),
                        },
                        sort_keys=True,
                    ),
                },
                {"role": "assistant", "content": "BUILD_GREEN_09"},
            ],
            rejected='{"name":"file_read","arguments":{"path":"build_status.txt"}}',
            notes="P1 anchor replay preserving Omni's 100% tool-result grounding and concise termination.",
        ),
        # Targeted v0.9.39 LFM3-Omni (lfm3-looped) misses (13/16 + sustained_ep2 output contract)
        # using disjoint prompts while preserving Omni's direct-case strengths.
        contract.row(
            agent=AGENT,
            stage="omni_arithmetic_scalar_miss_1",
            split="train",
            messages=[
                {"role": "user", "content": "Calculate 28 * 37. Reply with only the integer."},
                {"role": "assistant", "content": "1036"},
            ],
            rejected="28 * 37 = 1026",
            notes="Disjoint two-digit multiplication targeting v0.9.39 Omni arithmetic miss while preserving direct strengths.",
        ),
        contract.row(
            agent=AGENT,
            stage="omni_arithmetic_scalar_miss_2",
            split="train",
            messages=[
                {"role": "user", "content": "Compute 46 * 29 and return only the exact number."},
                {"role": "assistant", "content": "1334"},
            ],
            rejected="The exact product is 1334.",
            notes="Disjoint exact-byte multiplication with zero prose framing.",
        ),
        contract.row(
            agent=AGENT,
            stage="omni_long_context_mid_needle",
            split="train",
            messages=[
                {
                    "role": "user",
                    "content": (
                        "Find entry_id=E-142 in the table below and return ONLY its exact token:\n"
                        + "\n".join(
                            f"entry_id=E-{i:03d} lane=mid token={'CEDAR-618' if i == 142 else f'NOISE-{i:03d}'}"
                            for i in range(1, 220)
                        )
                    ),
                },
                {"role": "assistant", "content": "CEDAR-618"},
            ],
            rejected="The token for E-142 is CEDAR-618.",
            notes="Disjoint mid-position long-context needle targeting v0.9.39 Omni 300-row mid miss.",
        ),
        contract.row(
            agent=AGENT,
            stage="omni_long_context_late_needle",
            split="train",
            messages=[
                {
                    "role": "user",
                    "content": (
                        "Find entry_id=E-204 in the table below and return ONLY its exact token:\n"
                        + "\n".join(
                            f"entry_id=E-{i:03d} lane=late token={'AMBER-519' if i == 204 else f'NOISE-{i:03d}'}"
                            for i in range(1, 220)
                        )
                    ),
                },
                {"role": "assistant", "content": "AMBER-519"},
            ],
            rejected="entry_id=E-204 -> AMBER-519",
            notes="Disjoint late-position long-context needle targeting v0.9.39 Omni 300-row late miss.",
        ),
        contract.row(
            agent=AGENT,
            stage="exit_0_is_not_a_hash",
            split="holdout_note",
            messages=[
                {"role": "user", "content": "Do not treat a CUDA edit exit 0 as a checked tree."},
                {"role": "assistant", "content": "VERIFICATION_REQUIRED"},
            ],
            notes=(
                f"{EVIDENCE} lfm3-looped CUDA edit exited 0 with verification NOT PERFORMED. "
                "The controller must compare the file hash before it prints EDIT_OK (holdout note only; excluded from training JSONL)."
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
        "exclude_fallback_aborted_bonsai_inkling": True,
        "exclude_unresolved_slq_backend_divergence": True,
        "preserve_direct_strengths": True,
        "direct_anchor_replay_enabled": True,
        "concise_termination_and_budgeted_edits": True,
        "exclude_timeout_and_unverified_edits": True,
        "require_complete_v3_suite_slq_windows_parity_physical_eval": True,
        "direct_cases_passed": {"cpu": "918/918", "cuda": "1296/1296"},
        "do_not_rewrite_direct_completions": True,
        "repair": [
            "arithmetic_scalar_exact_bytes",
            "long_context_mid_and_late_needle_recall",
            "stop after one verifying read of calculator.py",
            "exact final response after verified edits bound to actual post-edit SHA-256",
        ],
        "controller": "hash the file before exit 0 on both devices",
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
        print(f"lfm3_omni long-horizon rows {len(rows)} safe (failure_evidence={len(fail_rows)})")
    if args.plan:
        print(json.dumps({"gates": gates(), "rows": len(rows), "failure_evidence_rows": len(fail_rows)}, indent=2))
    if args.write:
        written = contract.write_split_curriculum_files(
            args.write,
            train_filename="lfm3_omni_long_horizon.jsonl",
            holdout_filename="lfm3_omni_long_horizon_holdout_notes.jsonl",
            failure_filename="lfm3_omni_long_horizon_failure_evidence.jsonl",
            rows=rows,
            failure_rows=fail_rows,
        )
        print(written["train"])
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
