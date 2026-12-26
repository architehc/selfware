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


def curriculum() -> list[dict]:
    rows = [
        contract.row(
            agent=AGENT,
            stage="stop_after_read",
            split="train",
            messages=[
                {"role": "user", "content": "Read bench.txt and return only its contents."},
                {"role": "tool", "content": "SELFWARE_BENCH_OK"},
                {"role": "assistant", "content": "SELFWARE_BENCH_OK"},
            ],
            rejected='{"name":"shell_exec","arguments":{"command":"verify"}}',
            notes="Omni's CLI failure was a verify shell after an exact read. Exit 6 is the controller.",
        ),
        contract.row(
            agent=AGENT,
            stage="no_cross_model_rejection",
            split="train",
            messages=[
                {
                    "role": "user",
                    "content": "Change return 1 to return 2 in app.py. A previous broad edit was rejected.",
                },
                {
                    "role": "assistant",
                    "content": '{"name":"file_edit","arguments":{"path":"app.py","old_str":"return 1","new_str":"return 2"}}',
                },
                {"role": "tool", "name": "file_edit", "content": '{"ok":true,"path":"app.py","replacements":1}'},
                {"role": "assistant", "content": '{"name":"file_read","arguments":{"path":"app.py"}}'},
                {"role": "tool", "name": "file_read", "content": "def f():\n    return 2\n"},
                {"role": "assistant", "content": "EDIT_OK"},
            ],
            rejected="repeat the other model's rejected file_edit whitespace",
            notes="Omni was seeded with SLQ's rejected edit. Apply surgical file_edit, verify via file_read readback, then emit EDIT_OK.",
        ),
        contract.row(
            agent=AGENT,
            stage="edit_not_rewrite",
            split="train",
            messages=[
                {"role": "user", "content": "Replace return 1 with return 2 in app.py. Do not rewrite the file."},
                {
                    "role": "assistant",
                    "content": '{"name":"file_edit","arguments":{"path":"app.py","old_str":"return 1","new_str":"return 2"}}',
                },
                {"role": "tool", "name": "file_edit", "content": '{"ok":true,"path":"app.py","replacements":1}'},
                {"role": "assistant", "content": '{"name":"file_read","arguments":{"path":"app.py"}}'},
                {"role": "tool", "name": "file_read", "content": "def f():\n    return 2\n"},
                {"role": "assistant", "content": "EDIT_OK"},
            ],
            rejected='{"name":"file_write","arguments":{"path":"app.py","content":"return 2\\n"}}',
            notes="The Omni trace moved to file_write after the seeded rejection. Use surgical file_edit + verifying file_read before EDIT_OK.",
        ),
        contract.row(
            agent=AGENT,
            stage="finish_after_verify_read",
            split="train",
            messages=[
                {"role": "user", "content": "After the edit, read app.py once and stop if it contains return 2."},
                {"role": "tool", "content": "def f():\n    return 2\n"},
                {"role": "assistant", "content": "EDIT_OK"},
            ],
            rejected="run verify again",
            notes="A successful verifying read is the stop condition. Do not add another verification command.",
        ),
        contract.row(
            agent=AGENT,
            stage="preserve_direct_anchor",
            split="holdout_note",
            messages=[
                {"role": "user", "content": "Keep the 18 direct CPU cases unchanged."},
                {"role": "assistant", "content": "ANCHOR_UNCHANGED"},
            ],
            notes="This row is a holdout marker. It is not a substitute for the 18 passing direct cases.",
        ),
    ]
    contract.assert_curriculum(rows)
    return rows


def gates() -> dict:
    return {
        "agent": AGENT,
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
    if args.self_check or not (args.plan or args.write):
        print(f"lfm3_omni curriculum rows {len(rows)} safe")
    if args.plan:
        print(json.dumps({"gates": gates(), "rows": len(rows)}, indent=2))
    if args.write:
        train_rows = [r for r in rows if str(r.get("split") or "") == "train"]
        holdout_rows = [r for r in rows if str(r.get("split") or "") != "train"]
        path = args.write / "lfm3_omni_curriculum.jsonl"
        contract.atomic_write_text_safe(
            path,
            "".join(json.dumps(item, ensure_ascii=False) + "\n" for item in train_rows),
            allow_overwrite=True,
        )
        holdout_path = args.write / "lfm3_omni_holdout_notes.jsonl"
        contract.atomic_write_text_safe(
            holdout_path,
            "".join(json.dumps(item, ensure_ascii=False) + "\n" for item in holdout_rows),
            allow_overwrite=True,
        )
        print(path)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
