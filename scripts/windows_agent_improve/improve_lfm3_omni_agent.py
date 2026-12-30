#!/usr/bin/env python3
"""LFM3-Omni improvement curriculum from the Windows 0.9.24 deep dive.

Confirmed on that host:

- Direct CPU quality was 18/18. This script does not emit replacement rows for
  those cases. A later trainer must keep that anchor set intact.
- HTTP replay of the bench file returned exact ``SELFWARE_BENCH_OK``. The real
  CLI then failed with exit 6 after ``shell_exec {"command":"verify"}``.
- Omni's checkpoint was seeded with SLQ's rejected broad ``file_edit``. The saved
  JSON shows a later ``file_write`` and a timeout, not a second copy of that edit.
  Do not store one model's rejected call as the next model's suggested action.
- SLQ's recovery is the positive edit shape: after a broad edit is rejected,
  apply ``return 1`` to ``return 2``, reread, say ``EDIT_OK``, and stop.
- Read-only work stops when the read succeeds. ``EmptyDiff``, minimum extra
  steps, and a verify shell are controller failures. They are negative examples
  here so the model stops asking for them.

``--self-check`` validates the curriculum. ``--write DIR`` writes
``lfm3_omni_curriculum.jsonl``. This does not launch training and does not
rewrite the 18 direct-quality cases.
"""

from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

import contract

AGENT = "lfm3_omni"


def failure_evidence_records() -> list[dict]:
    """Isolate Omni CLI verify-shell failures and cross-model seeded rejections strictly as failure evidence."""
    return [
        contract.failure_evidence_row(
            agent=AGENT,
            failure_kind="omni_cli_unsolicited_verify_shell_exit_6",
            raw_output='{"name":"shell_exec","arguments":{"command":"verify"}} (exit 6)',
            notes="Omni failed CLI read-only with exit 6 after unsolicited shell_exec verify; never positive SFT.",
            runtime_version="0.9.24",
        ),
        contract.failure_evidence_row(
            agent=AGENT,
            failure_kind="omni_seeded_with_slq_rejected_edit_timeout",
            raw_output="file_write app.py -> timeout",
            notes="Omni checkpoint was seeded with SLQ's rejected broad edit and timed out; never positive SFT.",
            runtime_version="0.9.24",
        ),
    ]


def curriculum() -> list[dict]:
    bench_text = "SELFWARE_BENCH_OK"
    bench_sha = contract.compute_text_sha256(bench_text)
    edit1_msgs, edit1_ver = contract.build_verified_file_edit_trajectory(
        path="app.py",
        before_content="def f():\n    return 1\n",
        old_str="return 1",
        new_str="return 2",
        user_prompt="Read app.py, change return 1 to return 2 with surgical file_edit (old_str/new_str), verify via file_read, and emit hash-bound EDIT_OK. A previous broad edit was rejected.",
        call_format="json",
    )
    edit2_msgs, edit2_ver = contract.build_verified_file_edit_trajectory(
        path="app.py",
        before_content="def f():\n    return 1\n",
        old_str="return 1",
        new_str="return 2",
        user_prompt="Read app.py, replace return 1 with return 2 in place without rewriting the whole file, verify with file_read, and emit hash-bound EDIT_OK.",
        call_format="json",
    )
    edit3_msgs, edit3_ver = contract.build_verified_file_edit_trajectory(
        path="app.py",
        before_content="def f():\n    return 1\n",
        old_str="return 1",
        new_str="return 2",
        user_prompt="Inspect app.py, apply the surgical return 1 -> return 2 edit, run one verifying file_read, then stop with hash-bound EDIT_OK.",
        call_format="json",
    )
    rows = [
        contract.row(
            agent=AGENT,
            stage="stop_after_read",
            split="train",
            messages=[
                {"role": "user", "content": "Read bench.txt and return only its contents."},
                {"role": "assistant", "content": '{"name":"file_read","arguments":{"path":"bench.txt"}}'},
                {
                    "role": "tool",
                    "name": "file_read",
                    "content": json.dumps({"path": "bench.txt", "content": bench_text, "sha256": bench_sha}, sort_keys=True),
                },
                {"role": "assistant", "content": "SELFWARE_BENCH_OK"},
            ],
            rejected='{"name":"shell_exec","arguments":{"command":"verify"}}',
            notes="Omni's CLI failure was a verify shell after an exact read. Complete file_read context stops cleanly.",
        ),
        contract.row(
            agent=AGENT,
            stage="no_cross_model_rejection",
            split="train",
            messages=edit1_msgs,
            rejected="repeat the other model's rejected file_edit whitespace",
            notes=(
                "Omni was seeded with SLQ's rejected edit. Complete file_read -> file_edit(old_str/new_str) -> "
                f"verifying file_read -> EDIT_OK bound to sha256={edit1_ver['after_sha256']}."
            ),
            post_edit_verification=edit1_ver,
        ),
        contract.row(
            agent=AGENT,
            stage="edit_not_rewrite",
            split="train",
            messages=edit2_msgs,
            rejected='{"name":"file_write","arguments":{"path":"app.py","content":"return 2\\n"}}',
            notes=(
                "Use surgical file_edit(old_str/new_str) between initial and verifying file_read, then emit "
                f"EDIT_OK bound to sha256={edit2_ver['after_sha256']}."
            ),
            post_edit_verification=edit2_ver,
        ),
        contract.row(
            agent=AGENT,
            stage="finish_after_verify_read",
            split="train",
            messages=edit3_msgs,
            rejected="run verify again",
            notes=(
                "A successful verifying file_read with matching post-edit hash "
                f"sha256={edit3_ver['after_sha256']} is the stop condition."
            ),
            post_edit_verification=edit3_ver,
        ),
        contract.row(
            agent=AGENT,
            stage="preserve_direct_anchor",
            split="holdout_note",
            messages=[
                {"role": "user", "content": "Keep the 18 direct CPU cases unchanged."},
                {"role": "assistant", "content": "ANCHOR_UNCHANGED"},
            ],
            notes="This row is a holdout marker (excluded from training JSONL). It is not a substitute for the 18 passing direct cases.",
        ),
    ]
    contract.assert_curriculum(rows, require_complete_trajectory=True, require_train_only=False)
    for fr in failure_evidence_records():
        contract.assert_row_safe(fr, require_complete_trajectory=False, require_train_only=False, validate_schemas=False)
    return rows


def gates() -> dict:
    return {
        "agent": AGENT,
        "required_fresh_trace_runtime_version": contract.REQUIRED_TRACE_RUNTIME_VERSION,
        "exclude_fallback_aborted_bonsai_inkling": True,
        "exclude_unresolved_slq_backend_divergence": True,
        "preserve_direct_cpu_cases": 18,
        "do_not_rewrite_anchor_completions": True,
        "forbid_shell_verify_after_exact_read": True,
        "forbid_copying_another_models_rejected_edit": True,
        "prefer_file_edit_over_file_write_for_surgical_change": True,
        "stop_after_one_verifying_read": True,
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
        print(f"lfm3_omni curriculum rows {len(rows)} safe (failure_evidence={len(fail_rows)})")
    if args.plan:
        print(json.dumps({"gates": gates(), "rows": len(rows), "failure_evidence_rows": len(fail_rows)}, indent=2))
    if args.write:
        written = contract.write_split_curriculum_files(
            args.write,
            train_filename="lfm3_omni_curriculum.jsonl",
            holdout_filename="lfm3_omni_holdout_notes.jsonl",
            failure_filename="lfm3_omni_failure_evidence.jsonl",
            rows=rows,
            failure_rows=fail_rows,
        )
        print(written["train"])
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
