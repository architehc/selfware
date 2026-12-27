"""Immutable append-only receipt writers and Markdown summary renderer for Mobile Contract Gym."""

from __future__ import annotations

import json
from pathlib import Path
import sys
from typing import Any, Mapping, Union

_WAI_DIR = Path(__file__).resolve().parents[1] / "windows_agent_improve"
if str(_WAI_DIR) not in sys.path:
    sys.path.insert(0, str(_WAI_DIR))

import contract as base_contract  # noqa: E402


def write_receipt(
    path: Union[Path, str],
    receipt: Mapping[str, Any],
    *,
    allow_overwrite: bool = False,
) -> Path:
    """Atomically write JSON receipt via `O_CREAT | O_EXCL | O_NOFOLLOW` temp file (append-only by default)."""
    return base_contract.atomic_write_text_safe(
        Path(path),
        json.dumps(receipt, indent=2, ensure_ascii=False) + "\n",
        allow_overwrite=bool(allow_overwrite),
    )


def write_markdown(
    path: Union[Path, str],
    markdown: str,
    *,
    allow_overwrite: bool = False,
) -> Path:
    """Atomically write Markdown summary via `O_CREAT | O_EXCL | O_NOFOLLOW` temp file (append-only by default)."""
    return base_contract.atomic_write_text_safe(
        Path(path),
        markdown,
        allow_overwrite=bool(allow_overwrite),
    )


def render_markdown_summary(receipt: Mapping[str, Any]) -> str:
    """Render an operator-readable Markdown summary keeping runtime verification separate from task quality."""
    total_raw = int(receipt["total"])
    total = max(total_raw, 1)
    original = int(receipt["original_passed"])
    heldout = int(receipt["heldout_passed"])
    passed_sum = original + heldout
    lines = [
        f"# Mobile Contract Gym Baseline — `{receipt['model_id']}`",
        "",
        f"- `runtime_verified={receipt['runtime_verified']}`",
        f"- `verified_backend={receipt['verified_backend']}`",
    ]
    if "loopback_transport_verified" in receipt or "zero_egress_verified" in receipt:
        lines.append(
            f"- `loopback_transport_verified={receipt.get('loopback_transport_verified')}`, "
            f"`zero_egress_verified={receipt.get('zero_egress_verified')}`"
        )
    lines.extend(
        [
            f"- Overall: **{passed_sum}/{total_raw} ({round(100 * passed_sum / total, 2)}%)**",
            f"- Original: **{original} passed**",
            f"- Held-out: **{heldout} passed**",
            "",
            "| Scenario | Split | Passed |",
            "|---|---|---:|",
        ]
    )
    for result in receipt["results"]:
        lines.append(f"| `{result['task_id']}` | `{result['split']}` | `{result['passed']}` |")
    return "\n".join(lines) + "\n"
